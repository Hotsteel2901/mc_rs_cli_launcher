//! HTTP transport, adaptive multi-source routing, segmented parallel Range
//! downloads, mid-stream Range resume, streaming SHA-1 verification and batch
//! scheduling.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io::{BufWriter, IsTerminal, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use indicatif::{ProgressBar, ProgressStyle};
use rayon::prelude::*;
use sha1::{Digest, Sha1};

use crate::progress;
use crate::util;

const USER_AGENT: &str = concat!("hot-rs-launcher/", env!("CARGO_PKG_VERSION"));

/// Files at or above this size are eligible for parallel HTTP Range segmented
/// downloads when the server advertises `Accept-Ranges: bytes`.
const CHUNK_THRESHOLD_BYTES: u64 = 4 * 1024 * 1024;
const MIN_CHUNK_BYTES: u64 = 1024 * 1024;
const MAX_CHUNKS: usize = 6;
/// Minimum already-downloaded prefix before attempting mid-stream Range resume.
const RESUME_MIN_BYTES: u64 = 256 * 1024;

/// One process-wide agent keeps TLS sessions and HTTP/1.1 connections alive.
/// This matters most for assets: thousands of tiny files to the same host used
/// to pay a fresh TCP+TLS handshake per file. ureq's default per-host idle
/// limit is one, so raise it to cover the worker pool.
static HTTP_AGENT: OnceLock<ureq::Agent> = OnceLock::new();
/// Optional explicit proxy (`--proxy` or `HTTPS_PROXY`). Must be set before the
/// first request; the agent is built lazily and kept for the process lifetime.
static PROXY_URL: OnceLock<Option<String>> = OnceLock::new();

/// Global bandwidth cap in bytes/sec (0 = unlimited).
static MAX_SPEED_BPS: AtomicU64 = AtomicU64::new(0);
/// Toggle for segmented parallel Range downloads on large files.
static CHUNKED_ENABLED: AtomicBool = AtomicBool::new(true);
static CHUNK_LANES: AtomicUsize = AtomicUsize::new(0);
static NEXT_ALLOWED: OnceLock<Mutex<Instant>> = OnceLock::new();
struct ChunkLanes(usize);
impl ChunkLanes {
    fn take(wanted: usize) -> Option<Self> {
        let budget = rayon::current_num_threads().clamp(1, 64);
        let prior = CHUNK_LANES
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                let count = budget.saturating_sub(used).min(wanted);
                (count >= 2).then_some(used + count)
            })
            .ok()?;
        Some(Self(wanted.min(budget - prior)))
    }
}
impl Drop for ChunkLanes {
    fn drop(&mut self) {
        CHUNK_LANES.fetch_sub(self.0, Ordering::AcqRel);
    }
}

/// Configure an HTTP(S) proxy for every subsequent request. Socks proxies need
/// ureq's optional `socks` feature, so they are rejected with a clear message.
pub fn set_proxy(url: Option<&str>) -> Result<(), String> {
    let cleaned = url.map(str::trim).filter(|value| !value.is_empty());
    if let Some(value) = cleaned {
        let lower = value.to_ascii_lowercase();
        if lower.starts_with("socks") {
            return Err(
                "SOCKS proxies are not supported by this build; use an HTTP(S) proxy".into(),
            );
        }
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            return Err("Invalid proxy URL".into());
        }
    }
    let _ = PROXY_URL.set(cleaned.map(String::from));
    Ok(())
}

/// Set the global download speed limit in bytes per second (`0` = unlimited).
pub fn set_max_speed(bytes_per_sec: u64) {
    if MAX_SPEED_BPS.swap(bytes_per_sec, Ordering::AcqRel) != bytes_per_sec {
        if let Some(next) = NEXT_ALLOWED.get() {
            *next.lock().unwrap_or_else(|p| p.into_inner()) = Instant::now()
        }
    }
}

pub fn max_speed() -> u64 {
    MAX_SPEED_BPS.load(Ordering::Relaxed)
}

/// Parse a human speed limit such as `"0"`, `"unlimited"`, `"5M"`, `"500K"`,
/// `"10MB"`, or a raw bytes/sec number.
pub fn parse_speed_limit(value: &str) -> Result<u64, String> {
    let raw = value.trim();
    if raw.is_empty()
        || raw.eq_ignore_ascii_case("0")
        || raw.eq_ignore_ascii_case("unlimited")
        || raw.eq_ignore_ascii_case("off")
        || raw.eq_ignore_ascii_case("none")
    {
        return Ok(0);
    }
    let upper = raw.to_ascii_uppercase();
    let trimmed = upper.trim_end_matches("/S");
    let (number, scale) = if let Some(rest) = trimmed.strip_suffix("GB") {
        (rest, 1024.0 * 1024.0 * 1024.0)
    } else if let Some(rest) = trimmed.strip_suffix('G') {
        (rest, 1024.0 * 1024.0 * 1024.0)
    } else if let Some(rest) = trimmed.strip_suffix("MB") {
        (rest, 1024.0 * 1024.0)
    } else if let Some(rest) = trimmed.strip_suffix('M') {
        (rest, 1024.0 * 1024.0)
    } else if let Some(rest) = trimmed.strip_suffix("KB") {
        (rest, 1024.0)
    } else if let Some(rest) = trimmed.strip_suffix('K') {
        (rest, 1024.0)
    } else if let Some(rest) = trimmed.strip_suffix('B') {
        (rest, 1.0)
    } else {
        (trimmed, 1.0)
    };
    let number = number.trim();
    if number.is_empty()
        || number.matches('.').count() > 1
        || !number.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return Err(format!(
            "Invalid speed limit '{raw}'. Use formats like 5M, 500K, 10MB, or 0."
        ));
    }
    let parsed: f64 = number
        .parse()
        .map_err(|_| format!("Invalid speed limit '{raw}'"))?;
    if !parsed.is_finite() || parsed < 0.0 {
        return Err(format!("Invalid speed limit '{raw}'"));
    }
    let bps = (parsed * scale).round();
    if bps <= 0.0 {
        return Ok(0);
    }
    if bps > u64::MAX as f64 {
        return Err(format!("Speed limit too large: '{raw}'"));
    }
    Ok((bps as u64).max(1024))
}

pub fn set_chunked_download(enabled: bool) {
    CHUNKED_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn chunked_download_enabled() -> bool {
    CHUNKED_ENABLED.load(Ordering::Relaxed)
}

fn env_proxy() -> Option<String> {
    [
        "HTTPS_PROXY",
        "https_proxy",
        "HTTP_PROXY",
        "http_proxy",
        "ALL_PROXY",
        "all_proxy",
    ]
    .iter()
    .find_map(|name| {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    })
}

fn bypass_proxy(url: &str, exclusions: &str) -> bool {
    let Ok(target) = url::Url::parse(url) else {
        return false;
    };
    if matches!(target.host(),Some(url::Host::Ipv4(ip)) if ip.is_loopback())
        || matches!(target.host(),Some(url::Host::Ipv6(ip)) if ip.is_loopback())
    {
        return true;
    }
    let Some(host) = target.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    exclusions.split(',').map(str::trim).any(|rule| {
        if rule == "*" {
            return true;
        }
        let name = match rule.rsplit_once(':') {
            Some((name, port)) if !name.contains(':') => {
                if port.parse::<u16>().ok() != target.port_or_known_default() {
                    return false;
                }
                name
            }
            _ => rule,
        };
        let name = name
            .trim_start_matches("*.")
            .trim_start_matches('.')
            .to_ascii_lowercase();
        !name.is_empty() && (host == name || host.ends_with(&format!(".{name}")))
    })
}
fn client_for(url: &str, private: bool) -> &'static ureq::Agent {
    static LOCAL: OnceLock<ureq::Agent> = OnceLock::new();
    static PRIVATE: OnceLock<ureq::Agent> = OnceLock::new();
    static PRIVATE_LOCAL: OnceLock<ureq::Agent> = OnceLock::new();
    static NO_PROXY: OnceLock<String> = OnceLock::new();
    let local = bypass_proxy(
        url,
        NO_PROXY.get_or_init(|| {
            std::env::var("NO_PROXY")
                .or_else(|_| std::env::var("no_proxy"))
                .unwrap_or_default()
        }),
    );
    let slot = match (local, private) {
        (true, true) => &PRIVATE_LOCAL,
        (true, false) => &LOCAL,
        (false, true) => &PRIVATE,
        (false, false) => &HTTP_AGENT,
    };
    slot.get_or_init(|| {
        let mut builder = ureq::AgentBuilder::new()
            .try_proxy_from_env(false)
            .max_idle_connections(512)
            .max_idle_connections_per_host(128)
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(25))
            .timeout_write(Duration::from_secs(25));
        if private {
            builder = builder.redirects(0)
        }
        if !local {
            if let Some(proxy) = PROXY_URL.get().cloned().flatten().or_else(env_proxy) {
                match ureq::Proxy::new(&proxy) {
                    Ok(proxy) => builder = builder.proxy(proxy),
                    Err(_) => crate::warn_msg!("Ignoring invalid proxy configuration"),
                }
            }
        }
        builder.build()
    })
}
pub(crate) fn auth_agent(url: &str) -> &'static ureq::Agent {
    client_for(url, true)
}
fn http_agent(url: &str) -> &'static ureq::Agent {
    client_for(url, false)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SourceMode {
    /// Official first for metadata/libraries; assets mirror-first after speed
    /// probe. Adaptive circuit-breaking shifts traffic away from throttled
    /// origins. Authenticated traffic never uses a mirror.
    Auto = 0,
    Official = 1,
    BmclApi = 2,
}
static SOURCE_MODE: AtomicU8 = AtomicU8::new(0);

pub fn set_source_mode(mode: SourceMode) {
    SOURCE_MODE.store(mode as u8, Ordering::Relaxed);
}
fn get_source_mode() -> SourceMode {
    match SOURCE_MODE.load(Ordering::Relaxed) {
        1 => SourceMode::Official,
        2 => SourceMode::BmclApi,
        _ => SourceMode::Auto,
    }
}

/// The process-wide source choice (CLI flag or TUI setting).
pub fn source_mode() -> SourceMode {
    get_source_mode()
}

/// No ICMP/geolocation probe: local commands must work without a network.
pub fn resolve_source_mode(manual: Option<SourceMode>) -> SourceMode {
    manual.unwrap_or(SourceMode::Auto)
}

/// Match the parsed origin, never arbitrary substrings or look-alike domains.
fn mirror_url(original: &str) -> String {
    let Ok(mut url) = url::Url::parse(original) else {
        return original.into();
    };
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return original.into();
    }
    let raw_path = url.path().to_string();
    let new_path = match url.host_str().unwrap_or("") {
        "launchermeta.mojang.com"
        | "launcher.mojang.com"
        | "piston-meta.mojang.com"
        | "piston-data.mojang.com" => raw_path,
        "resources.download.minecraft.net" => format!("/assets{raw_path}"),
        "libraries.minecraft.net" | "maven.minecraftforge.net" | "maven.fabricmc.net" => {
            format!("/maven{raw_path}")
        }
        "files.minecraftforge.net" if raw_path.starts_with("/maven/") => raw_path,
        "maven.neoforged.net" => {
            if let Some(rest) = raw_path.strip_prefix("/releases") {
                format!("/maven{rest}")
            } else {
                return original.into();
            }
        }
        "meta.fabricmc.net" => format!("/fabric-meta{raw_path}"),
        _ => return original.into(),
    };
    if url.set_host(Some("bmclapi2.bangbang93.com")).is_err() {
        return original.into();
    }
    url.set_path(&new_path);
    url.into()
}

pub fn source_label_for_url(url: &str) -> &'static str {
    let Ok(parsed) = url::Url::parse(url) else {
        return "Direct";
    };
    match parsed.host_str().unwrap_or("") {
        "bmclapi2.bangbang93.com" => "BMCLAPI",
        "mod.mcimirror.top" => "MCIM",
        host if host.contains("mojang.com") || host.contains("minecraft.net") => "Official",
        host if host.contains("modrinth.com") => "Modrinth",
        host if host.contains("forgecdn.net") || host.contains("curseforge.com") => "CurseForge",
        host if host.contains("fabricmc.net") => "Fabric",
        host if host.contains("quiltmc.org") => "Quilt",
        host if host.contains("neoforged.net") => "NeoForge",
        host if host.contains("minecraftforge.net") => "Forge",
        _ => "Direct",
    }
}

fn source_urls(url: &str, mode: SourceMode) -> Vec<String> {
    let mirrored = mirror_url(url);
    match mode {
        SourceMode::Official => vec![url.into()],
        SourceMode::BmclApi => vec![mirrored],
        SourceMode::Auto if mirrored != url => vec![url.into(), mirrored],
        SourceMode::Auto => vec![url.into()],
    }
}

// ─── Adaptive Source Health & Circuit Breaker ─────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OriginSlot {
    Official,
    BmclApi,
}

#[derive(Clone, Debug, Default)]
struct OriginStats {
    ewma_bps: f64,
    ewma_ms: f64,
    successes: u64,
    failures: u64,
    consecutive_failures: u32,
    cooldown_until: Option<Instant>,
}

impl OriginStats {
    fn is_cooling_down(&self) -> bool {
        self.cooldown_until
            .is_some_and(|until| Instant::now() < until)
    }

    fn record_ok(&mut self, bytes: u64, elapsed: Duration) {
        self.successes += 1;
        self.consecutive_failures = 0;
        self.cooldown_until = None;
        let secs = elapsed.as_secs_f64().max(0.001);
        let bps = bytes as f64 / secs;
        let ms = elapsed.as_secs_f64() * 1000.0;
        if self.ewma_bps <= 0.0 {
            self.ewma_bps = bps;
            self.ewma_ms = ms;
        } else {
            self.ewma_bps = self.ewma_bps * 0.75 + bps * 0.25;
            self.ewma_ms = self.ewma_ms * 0.75 + ms * 0.25;
        }
    }

    fn record_err(&mut self, rate_limited: bool) {
        self.failures += 1;
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        let threshold = if rate_limited { 2 } else { 4 };
        if self.consecutive_failures >= threshold {
            let secs = if rate_limited { 20 } else { 12 };
            self.cooldown_until = Some(Instant::now() + Duration::from_secs(secs));
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SourceHealthSnapshot {
    pub official_bps: f64,
    pub official_ok: u64,
    pub official_err: u64,
    pub official_cooling: bool,
    pub bmcl_bps: f64,
    pub bmcl_ok: u64,
    pub bmcl_err: u64,
    pub bmcl_cooling: bool,
}

#[derive(Default)]
struct HealthBook {
    official: OriginStats,
    bmcl: OriginStats,
}

fn health_book() -> &'static Mutex<HealthBook> {
    static BOOK: OnceLock<Mutex<HealthBook>> = OnceLock::new();
    BOOK.get_or_init(|| Mutex::new(HealthBook::default()))
}

fn origin_slot(url: &str) -> Option<OriginSlot> {
    let parsed = url::Url::parse(url).ok()?;
    match parsed.host_str()? {
        "bmclapi2.bangbang93.com" => Some(OriginSlot::BmclApi),
        "launchermeta.mojang.com"
        | "launcher.mojang.com"
        | "piston-meta.mojang.com"
        | "piston-data.mojang.com"
        | "resources.download.minecraft.net"
        | "libraries.minecraft.net"
        | "maven.minecraftforge.net"
        | "files.minecraftforge.net"
        | "maven.fabricmc.net"
        | "meta.fabricmc.net"
        | "maven.neoforged.net" => Some(OriginSlot::Official),
        _ => None,
    }
}

fn record_source_ok(url: &str, bytes: u64, elapsed: Duration) {
    let Some(slot) = origin_slot(url) else {
        return;
    };
    if let Ok(mut book) = health_book().lock() {
        match slot {
            OriginSlot::Official => book.official.record_ok(bytes, elapsed),
            OriginSlot::BmclApi => book.bmcl.record_ok(bytes, elapsed),
        }
    }
}

fn record_source_err(url: &str, rate_limited: bool) {
    let Some(slot) = origin_slot(url) else {
        return;
    };
    if let Ok(mut book) = health_book().lock() {
        match slot {
            OriginSlot::Official => book.official.record_err(rate_limited),
            OriginSlot::BmclApi => book.bmcl.record_err(rate_limited),
        }
    }
}

pub fn source_health_snapshot() -> SourceHealthSnapshot {
    let Ok(book) = health_book().lock() else {
        return SourceHealthSnapshot::default();
    };
    SourceHealthSnapshot {
        official_bps: book.official.ewma_bps,
        official_ok: book.official.successes,
        official_err: book.official.failures,
        official_cooling: book.official.is_cooling_down(),
        bmcl_bps: book.bmcl.ewma_bps,
        bmcl_ok: book.bmcl.successes,
        bmcl_err: book.bmcl.failures,
        bmcl_cooling: book.bmcl.is_cooling_down(),
    }
}

// ─── Global Token-Bucket Rate Limiter ─────────────────────────────

fn throttle_bytes(bytes: u64) -> bool {
    let limit = MAX_SPEED_BPS.load(Ordering::Relaxed);
    if limit == 0 || bytes == 0 {
        return !progress::is_cancelled();
    }
    let lock = NEXT_ALLOWED.get_or_init(|| Mutex::new(Instant::now()));
    let wake_at = {
        let mut next = lock.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        if *next < now {
            *next = now;
        }
        let step = Duration::from_secs_f64(bytes as f64 / limit as f64);
        *next += step;
        *next
    };
    while Instant::now() < wake_at {
        if MAX_SPEED_BPS.load(Ordering::Acquire) != limit {
            break;
        }
        if progress::is_cancelled() {
            *lock.lock().unwrap_or_else(|p| p.into_inner()) = Instant::now();
            return false;
        }
        let remaining = wake_at.saturating_duration_since(Instant::now());
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }
    !progress::is_cancelled()
}

// ─── HTTP Requests ────────────────────────────────────────────────

pub type HttpResult = Result<(u16, Vec<u8>), String>;

pub fn http_request(
    method: &str,
    url: &str,
    body_data: Option<&[u8]>,
    json_data: Option<&serde_json::Value>,
    extra_headers: Option<&[(&str, &str)]>,
    timeout_secs: u64,
    max_retries: u32,
) -> HttpResult {
    // Never forward authenticated traffic or POST bodies to a mirror.
    let public_get =
        method == "GET" && extra_headers.is_none() && body_data.is_none() && json_data.is_none();
    let urls = if public_get {
        source_urls_with_health(url, get_source_mode(), false)
    } else {
        vec![url.into()]
    };
    let mut result = Err("No source available".into());
    for target in urls {
        let started = Instant::now();
        result = http_request_no_mirror(
            method,
            &target,
            body_data,
            json_data,
            extra_headers,
            timeout_secs,
            max_retries,
        );
        match &result {
            Ok((200..=299, body)) => {
                record_source_ok(&target, body.len() as u64, started.elapsed());
                break;
            }
            Ok((429 | 503, _)) => record_source_err(&target, true),
            Ok((500..=599, _)) | Err(_) => record_source_err(&target, false),
            _ => {}
        }
    }
    result
}

pub fn http_request_no_mirror(
    method: &str,
    url: &str,
    body_data: Option<&[u8]>,
    json_data: Option<&serde_json::Value>,
    extra_headers: Option<&[(&str, &str)]>,
    timeout_secs: u64,
    max_retries: u32,
) -> HttpResult {
    if max_retries == 0 {
        return Err("Request attempts must be greater than zero".into());
    }
    let agent = client_for(url, extra_headers.is_some());
    let mut last = Err("Request failed".into());
    for attempt in 0..max_retries {
        let mut request = agent
            .request(method, url)
            .timeout(Duration::from_secs(timeout_secs))
            .set("User-Agent", USER_AGENT);
        if let Some(headers) = extra_headers {
            for (key, value) in headers {
                request = request.set(key, value);
            }
        }
        let response = if let Some(json) = json_data {
            request.send_json(json.clone())
        } else if let Some(data) = body_data {
            request
                .set("Content-Type", "application/x-www-form-urlencoded")
                .send_bytes(data)
        } else {
            request.call()
        };
        let mut retry_after = None;
        last = match response {
            Ok(response) | Err(ureq::Error::Status(_, response)) => {
                let status = response.status();
                // Honour server back-pressure instead of guessing: 429/503 often
                // carry the delay the server actually wants.
                retry_after = response
                    .header("Retry-After")
                    .and_then(|value| value.trim().parse::<u64>().ok())
                    .map(|seconds| seconds.min(30));
                let mut body = Vec::new();
                match response.into_reader().read_to_end(&mut body) {
                    Ok(_) => Ok((status, body)),
                    Err(error) => Err(format!("Response read failed: {error}")),
                }
            }
            Err(error) => Err(error.to_string()),
        };
        let retry = match &last {
            Ok((status, _)) => *status == 429 || *status == 408 || *status >= 500,
            Err(_) => true,
        };
        if !retry {
            return last;
        }
        if attempt + 1 < max_retries {
            let backoff = retry_after.unwrap_or(1u64 << attempt.min(4));
            std::thread::sleep(Duration::from_millis(
                backoff.saturating_mul(1000) + retry_jitter_ms(),
            ));
        }
    }
    // Preserve the actual status and body (OAuth callers need error bodies).
    last
}

pub fn http_get(url: &str) -> HttpResult {
    http_request("GET", url, None, None, None, 30, 3)
}

pub fn http_post_json(url: &str, json: &serde_json::Value) -> HttpResult {
    http_request_no_mirror("POST", url, None, Some(json), None, 30, 3)
}

/// Reachability probe for diagnostics. Returns the status even for 4xx/5xx;
/// only transport failures are errors.
pub fn probe_url(url: &str, timeout_secs: u64) -> Result<u16, String> {
    match http_agent(url)
        .get(url)
        .timeout(Duration::from_secs(timeout_secs))
        .set("User-Agent", USER_AGENT)
        .call()
    {
        Ok(response) => Ok(response.status()),
        Err(ureq::Error::Status(status, _)) => Ok(status),
        Err(error) => Err(error.to_string()),
    }
}

fn retry_jitter_ms() -> u64 {
    let mut bytes = [0u8; 2];
    if getrandom::getrandom(&mut bytes).is_ok() {
        u64::from(u16::from_le_bytes(bytes)) % 400
    } else {
        0
    }
}

// ─── Mirror Benchmark / Speedtest ─────────────────────────────────

#[derive(Clone, Debug)]
pub struct MirrorBenchmark {
    pub id: String,
    pub name: String,
    pub url: String,
    pub latency_ms: Option<u64>,
    pub bytes: u64,
    pub speed_bps: f64,
    pub error: Option<String>,
}

/// Benchmark Mojang Official vs BMCLAPI concurrently using the real version
/// manifest payload so both latency (TTFB) and sustained throughput are measured.
pub fn benchmark_sources() -> (Vec<MirrorBenchmark>, &'static str) {
    const MANIFEST_OFFICIAL: &str =
        "https://launchermeta.mojang.com/mc/game/version_manifest_v2.json";
    let manifest_bmcl = mirror_url(MANIFEST_OFFICIAL);
    let targets = [
        ("official", "Mojang Official", MANIFEST_OFFICIAL.to_string()),
        ("bmcl", "BMCLAPI Mirror", manifest_bmcl),
    ];
    let results: Vec<MirrorBenchmark> = std::thread::scope(|scope| {
        let handles: Vec<_> = targets
            .iter()
            .map(|(id, name, url)| {
                let id = (*id).to_string();
                let name = (*name).to_string();
                let url = url.clone();
                scope.spawn(move || benchmark_one(&id, &name, &url))
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    });
    let recommended = match (results.first(), results.get(1)) {
        (Some(off), Some(bmcl)) => match (off.latency_ms, bmcl.latency_ms) {
            (Some(_), Some(_)) if bmcl.speed_bps > off.speed_bps * 1.15 => "bmcl",
            (Some(_), Some(_)) if off.speed_bps > bmcl.speed_bps * 1.15 => "official",
            (Some(ol), Some(bl)) if bl < ol => "bmcl",
            (Some(_), None) => "official",
            (None, Some(_)) => "bmcl",
            _ => "auto",
        },
        _ => "auto",
    };
    (results, recommended)
}

fn benchmark_one(id: &str, name: &str, url: &str) -> MirrorBenchmark {
    let started = Instant::now();
    match http_agent(url)
        .get(url)
        .timeout(Duration::from_secs(8))
        .set("User-Agent", USER_AGENT)
        .set("Accept-Encoding", "identity")
        .call()
    {
        Ok(response) if response.status() == 200 => {
            let ttfb = started.elapsed();
            let mut reader = response.into_reader();
            let mut buf = [0u8; 32768];
            let mut bytes = 0u64;
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => bytes += n as u64,
                    Err(error) => {
                        return MirrorBenchmark {
                            id: id.into(),
                            name: name.into(),
                            url: url.into(),
                            latency_ms: None,
                            bytes,
                            speed_bps: 0.0,
                            error: Some(error.to_string()),
                        };
                    }
                }
            }
            let total_secs = started.elapsed().as_secs_f64().max(0.001);
            MirrorBenchmark {
                id: id.into(),
                name: name.into(),
                url: url.into(),
                latency_ms: Some(ttfb.as_millis() as u64),
                bytes,
                speed_bps: bytes as f64 / total_secs,
                error: None,
            }
        }
        Ok(response) => MirrorBenchmark {
            id: id.into(),
            name: name.into(),
            url: url.into(),
            latency_ms: None,
            bytes: 0,
            speed_bps: 0.0,
            error: Some(format!("HTTP {}", response.status())),
        },
        Err(error) => MirrorBenchmark {
            id: id.into(),
            name: name.into(),
            url: url.into(),
            latency_ms: None,
            bytes: 0,
            speed_bps: 0.0,
            error: Some(error.to_string()),
        },
    }
}

// ─── Verification & Single-File Transactional Download ────────────

pub fn cached_file_valid(path: &Path, sha1: Option<&str>) -> bool {
    if !path.is_file() {
        return false;
    }
    if let Some(hash) = sha1 {
        if crate::verify::is_verified(path, hash) {
            return true;
        }
        let valid = util::sha1_file(path).is_ok_and(|actual| actual.eq_ignore_ascii_case(hash));
        if valid {
            crate::verify::record(path, hash);
        }
        return valid;
    }
    match path.extension().and_then(|e| e.to_str()) {
        Some("jar" | "zip") => {
            if crate::verify::is_verified(path, crate::verify::ZIP_MARKER) {
                return true;
            }
            let valid = util::is_jar_intact(path);
            if valid {
                crate::verify::record(path, crate::verify::ZIP_MARKER);
            }
            valid
        }
        Some("json") => {
            if crate::verify::is_verified(path, crate::verify::JSON_MARKER) {
                return true;
            }
            let valid = fs::read(path)
                .ok()
                .is_some_and(|data| serde_json::from_slice::<serde_json::Value>(&data).is_ok());
            if valid {
                crate::verify::record(path, crate::verify::JSON_MARKER);
            }
            valid
        }
        // No hash/format information: do not trust arbitrary pre-existing bytes.
        _ => false,
    }
}

/// A failed download never replaces an existing file; temporary files are removed on drop.
pub fn download_file(
    url: &str,
    dest: &Path,
    label: &str,
    sha1_expected: Option<&str>,
    max_retries: u32,
    show_progress: bool,
) -> Result<(), String> {
    download_file_inner(
        url,
        &[],
        dest,
        label,
        sha1_expected,
        None,
        max_retries,
        show_progress,
        false,
        None,
    )
}

/// Download a file when its expected size is known in advance (enables
/// zero-overhead segmented parallel Range downloads for large files).
#[allow(clippy::too_many_arguments)]
pub fn download_file_sized(
    url: &str,
    dest: &Path,
    label: &str,
    sha1_expected: Option<&str>,
    expected_size: Option<u64>,
    max_retries: u32,
    show_progress: bool,
) -> Result<(), String> {
    download_file_inner(
        url,
        &[],
        dest,
        label,
        sha1_expected,
        expected_size,
        max_retries,
        show_progress,
        false,
        None,
    )
}

/// Assets are numerous and small. `prefer_mirror` is chosen once per asset
/// batch (see [`prefer_mirror_for_assets`]); failures still fall back to the
/// other origin within the same attempt.
#[allow(dead_code)]
pub fn download_asset(
    url: &str,
    dest: &Path,
    label: &str,
    sha1_expected: Option<&str>,
    max_retries: u32,
    prefer_mirror: bool,
) -> Result<(), String> {
    download_file_inner(
        url,
        &[],
        dest,
        label,
        sha1_expected,
        None,
        max_retries,
        false,
        prefer_mirror,
        None,
    )
}

fn download_sources(url: &str, mode: SourceMode, prefer_mirror: bool) -> Vec<String> {
    let mut urls = source_urls(url, mode);
    if prefer_mirror && urls.len() > 1 {
        urls.reverse();
    }
    urls
}

fn source_urls_with_health(url: &str, mode: SourceMode, prefer_mirror: bool) -> Vec<String> {
    let mut urls = download_sources(url, mode, prefer_mirror);
    if mode == SourceMode::Auto && urls.len() > 1 {
        let snap = source_health_snapshot();
        let first_cooling = match origin_slot(&urls[0]) {
            Some(OriginSlot::Official) => snap.official_cooling,
            Some(OriginSlot::BmclApi) => snap.bmcl_cooling,
            None => false,
        };
        let second_cooling = match origin_slot(&urls[1]) {
            Some(OriginSlot::Official) => snap.official_cooling,
            Some(OriginSlot::BmclApi) => snap.bmcl_cooling,
            None => false,
        };
        if first_cooling && !second_cooling {
            urls.reverse();
        }
    }
    urls
}

/// Assets are many tiny latency-bound requests, so a wider pool than the
/// `--threads` value pays off: it trades idle sockets for roughly linear speedup
/// until the origin's bandwidth or per-IP limits are reached. BMCLAPI drops
/// connections when hammered with dozens of parallel TLS handshakes, so the
/// mirror keeps a lower ceiling than Mojang's CDN.
pub fn asset_worker_count(threads: usize, prefer_mirror: bool) -> usize {
    let scaled = threads.clamp(1, 64).saturating_mul(2).clamp(2, 64);
    if prefer_mirror {
        scaled.min(24)
    } else {
        scaled
    }
}

/// Fetch every URL completely and return the wall-clock time. `None` means the
/// source failed the sample, so it must not be picked.
fn probe_source(urls: &[String]) -> Option<Duration> {
    if urls.is_empty() {
        return None;
    }
    let started = Instant::now();
    for url in urls {
        if progress::is_cancelled() {
            return None;
        }
        let response = http_agent(url)
            .get(url)
            .timeout(Duration::from_secs(4))
            .set("User-Agent", USER_AGENT)
            .call()
            .ok()?;
        if response.status() != 200 {
            return None;
        }
        std::io::copy(&mut response.into_reader(), &mut std::io::sink()).ok()?;
    }
    Some(started.elapsed())
}

/// Compare the two asset origins with a small sample and report whether the
/// BMCLAPI mirror is faster. Running both probes concurrently keeps the worst
/// case (one origin unreachable) to a single probe timeout.
pub fn prefer_mirror_for_assets(hashes: &[String]) -> bool {
    let official: Vec<String> = hashes
        .iter()
        .filter_map(|hash| {
            let prefix = hash.get(..2)?;
            Some(format!(
                "https://resources.download.minecraft.net/{prefix}/{hash}"
            ))
        })
        .collect();
    let mirror: Vec<String> = official.iter().map(|url| mirror_url(url)).collect();
    if official.is_empty() || mirror.first() == official.first() {
        return false;
    }
    let (official_time, mirror_time) = std::thread::scope(|scope| {
        let official_probe = scope.spawn(|| probe_source(&official));
        let mirror_probe = scope.spawn(|| probe_source(&mirror));
        (
            official_probe.join().unwrap_or(None),
            mirror_probe.join().unwrap_or(None),
        )
    });
    match (official_time, mirror_time) {
        (Some(official), Some(mirror)) => mirror < official,
        (Some(_), None) => false,
        (None, Some(_)) => true,
        (None, None) => false,
    }
}

/// Optional shared byte counter passed by `download_batch` so aggregate CLI/TUI
/// throughput updates on every chunk instead of only when files complete.
type ByteSink<'a> = Option<&'a AtomicU64>;

#[allow(clippy::too_many_arguments)]
fn download_file_inner(
    url: &str,
    fallback_urls: &[String],
    dest: &Path,
    label: &str,
    sha1_expected: Option<&str>,
    expected_size: Option<u64>,
    max_retries: u32,
    show_progress: bool,
    prefer_mirror: bool,
    byte_sink: ByteSink<'_>,
) -> Result<(), String> {
    if max_retries == 0 {
        return Err("Download attempts must be greater than zero".into());
    }
    if let Some(hash) = sha1_expected {
        if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid SHA-1 in download metadata".into());
        }
    }
    if cache_matches(dest, sha1_expected, expected_size) {
        return Ok(());
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;

    let mut sources = source_urls_with_health(url, get_source_mode(), prefer_mirror);
    for extra in fallback_urls {
        if !extra.is_empty() && !sources.contains(extra) {
            sources.push(extra.clone());
        }
    }

    // Try segmented parallel Range download for large files (>= 4 MiB).
    if CHUNKED_ENABLED.load(Ordering::Relaxed)
        && should_probe_segmented(dest, expected_size, show_progress)
    {
        if let Some(result) = try_download_segmented(
            &sources,
            dest,
            label,
            sha1_expected,
            expected_size,
            show_progress,
            CHUNK_THRESHOLD_BYTES,
            byte_sink,
        ) {
            if result.is_ok()
                || progress::is_cancelled()
                || result.as_ref().is_err_and(|e| {
                    e == "Rate limited: retry later" || (sources.len() == 1 && permanent(e))
                })
            {
                return result;
            }
            // Fall through to single-stream download on segmented error.
        }
    }

    let mut last_error = String::new();
    // Preserve partial temp file across retry attempts when the server
    // supports byte ranges, so mid-stream drops resume instead of restarting.
    let mut resume: Option<ResumeState> = None;

    let mut disabled = HashSet::new();
    for attempt in 0..max_retries {
        let mut delay = 0;
        let before = resume.as_ref().map_or(0, |v| v.bytes);
        for source in &sources {
            if disabled.contains(source) {
                continue;
            }
            if progress::is_cancelled() {
                return Err("Download cancelled".into());
            }
            let started = Instant::now();
            match download_once(
                source,
                dest,
                label,
                sha1_expected,
                expected_size,
                show_progress,
                &mut delay,
                &mut resume,
                byte_sink,
            ) {
                Ok(written) => {
                    record_source_ok(source, written, started.elapsed());
                    return Ok(());
                }
                Err(error) => {
                    if permanent(&error) {
                        disabled.insert(source);
                    }
                    let rate_limited = error.contains("HTTP 429") || error.contains("HTTP 503");
                    record_source_err(source, rate_limited);
                    last_error = error;
                }
            }
            if progress::is_cancelled() {
                return Err("Download cancelled".into());
            }
        }
        if disabled.len() == sources.len() {
            break;
        }
        if delay > 60 {
            return Err("Rate limited: retry later".into());
        }
        let advanced = resume.as_ref().is_some_and(|st| st.bytes > before);
        if attempt + 1 < max_retries
            && (!advanced || delay > 0)
            && !cancellable_backoff(delay.max(1 << attempt.min(4)))
        {
            return Err("Download cancelled".into());
        }
    }
    // Dropping `resume` here automatically deletes any partial temp file.
    if let Some(state) = resume {
        undo_bytes(byte_sink, state.bytes);
    }
    Err(format!(
        "Download failed for {}: {last_error}",
        dest.display()
    ))
}

fn permanent(error: &str) -> bool {
    matches!(
        error,
        "HTTP 400" | "HTTP 401" | "HTTP 403" | "HTTP 404" | "HTTP 410" | "HTTP 451"
    )
}
fn cache_matches(path: &Path, sha: Option<&str>, size: Option<u64>) -> bool {
    size.is_none_or(|n| path.metadata().is_ok_and(|m| m.len() == n)) && cached_file_valid(path, sha)
}
fn undo_bytes(sink: ByteSink<'_>, n: u64) {
    if let Some(s) = sink {
        s.fetch_sub(n, Ordering::Relaxed);
    }
}
fn valid_slice(response: &ureq::Response, start: u64, end: u64, total: u64) -> bool {
    response.status() == 206
        && end >= start
        && end < total
        && response.header("Content-Range").is_some_and(|v| {
            v.trim()
                .eq_ignore_ascii_case(&format!("bytes {start}-{end}/{total}"))
        })
        && response
            .header("Content-Length")
            .is_none_or(|v| v.parse::<u64>().ok() == Some(end - start + 1))
        && response
            .header("Content-Encoding")
            .is_none_or(|v| v.eq_ignore_ascii_case("identity"))
}
fn retry_hint(response: &ureq::Response) -> u64 {
    response
        .header("Retry-After")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}
fn transfer_request(url: &str, timeout: u64) -> ureq::Request {
    let request = http_agent(url)
        .get(url)
        .set("User-Agent", USER_AGENT)
        .set("Accept-Encoding", "identity");
    // Whole-body timeouts include deliberate sleeps from --max-speed. The
    // socket connect and inactivity timeouts stay in force in either mode.
    if max_speed() == 0 {
        request.timeout(Duration::from_secs(timeout))
    } else {
        request
    }
}
fn should_probe_segmented(dest: &Path, expected_size: Option<u64>, show_progress: bool) -> bool {
    if let Some(size) = expected_size {
        return size >= CHUNK_THRESHOLD_BYTES;
    }
    // Only send an extra HEAD probe when the caller requested foreground
    // progress on an archive/binary (never for small JSON metadata or silent
    // background downloads without a known size).
    show_progress
        && !matches!(
            dest.extension().and_then(|e| e.to_str()),
            Some("json" | "txt" | "xml" | "sha1")
        )
}

/// Interruptible retry backoff so quitting the TUI does not leave a worker
/// sleeping for several seconds.
fn cancellable_backoff(seconds: u64) -> bool {
    let jitter = retry_jitter_ms();
    let total_ms = seconds.saturating_mul(1000) + jitter;
    let steps = total_ms.div_ceil(100).max(1);
    for _ in 0..steps {
        if progress::is_cancelled() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

// ─── Segmented Multi-Part Parallel Range Downloader ───────────────

fn probe_range_support(url: &str) -> Option<u64> {
    let response = http_agent(url)
        .head(url)
        .timeout(Duration::from_secs(5))
        .set("User-Agent", USER_AGENT)
        .call()
        .ok()?;
    if response.status() != 200 {
        return None;
    }
    let accepts = response
        .header("Accept-Ranges")
        .is_some_and(|v| v.to_ascii_lowercase().contains("bytes"));
    if !accepts {
        return None;
    }
    let length = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())?;
    Some(length)
}

fn write_all_at_offset(file: &fs::File, offset: u64, buf: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(buf, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut written = 0usize;
        while written < buf.len() {
            let n = file.seek_write(&buf[written..], offset + written as u64)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "failed to write chunk to file",
                ));
            }
            written += n;
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn try_download_segmented(
    sources: &[String],
    dest: &Path,
    label: &str,
    sha1_expected: Option<&str>,
    known_size: Option<u64>,
    show_progress: bool,
    min_threshold: u64,
    byte_sink: ByteSink<'_>,
) -> Option<Result<(), String>> {
    let primary = sources.first()?;
    let total_len = known_size.or_else(|| probe_range_support(primary))?;
    if total_len < min_threshold || total_len > i64::MAX as u64 {
        return None;
    }
    let lanes =
        ChunkLanes::take((total_len / (2 * MIN_CHUNK_BYTES)).clamp(2, MAX_CHUNKS as u64) as usize)?;
    let chunk_count = lanes.0;
    let chunk_size = total_len.div_ceil(chunk_count as u64);
    let mut ranges: Vec<(u64, u64)> = Vec::with_capacity(chunk_count);
    let mut start = 0u64;
    while start < total_len {
        let end = (start + chunk_size - 1).min(total_len - 1);
        ranges.push((start, end));
        start = end + 1;
    }
    if ranges.len() < 2 {
        return None;
    }

    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = match tempfile::NamedTempFile::new_in(parent) {
        Ok(file) => file,
        Err(e) => return Some(Err(e.to_string())),
    };
    if let Err(e) = temp.as_file().set_len(total_len) {
        return Some(Err(format!("Cannot pre-allocate file: {e}")));
    }

    let transfer_id = dest.to_string_lossy().to_string();
    let captured = progress::capture_active();
    let bar = if show_progress && !captured && std::io::stderr().is_terminal() {
        let pb = ProgressBar::new(total_len);
        if let Ok(style) = ProgressStyle::with_template(
            "  {spinner:.green} {msg} [{bar:28.cyan/blue}] {bytes}/{total_bytes} ({bytes_per_sec}, ETA {eta}) [x{prefix}]",
        ) {
            pb.set_style(style.progress_chars("█▉▊▋▌▍▎▏░"));
        }
        pb.set_prefix(ranges.len().to_string());
        pb.set_message(label.to_owned());
        pb
    } else {
        ProgressBar::hidden()
    };

    let downloaded = AtomicU64::new(0);
    let last_report = Mutex::new(Instant::now() - Duration::from_secs(1));
    let started = Instant::now();
    progress::transfer(&transfer_id, label, 0, Some(total_len), false);

    let file_ref = temp.as_file();
    let stop = AtomicBool::new(false);
    let chunk_errors: Vec<String> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(ranges.len());
        for (chunk_start, chunk_end) in ranges {
            let transfer_id = &transfer_id;
            let bar = &bar;
            let downloaded = &downloaded;
            let last_report = &last_report;
            let stop = &stop;
            handles.push(scope.spawn(move || -> Result<(), String> {
                download_chunk(
                    sources,
                    file_ref,
                    chunk_start,
                    chunk_end,
                    total_len,
                    transfer_id,
                    label,
                    bar,
                    downloaded,
                    last_report,
                    byte_sink,
                    stop,
                )
            }));
        }
        handles
            .into_iter()
            .filter_map(|handle| match handle.join() {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(error),
                Err(_) => Some("Chunk worker panicked".into()),
            })
            .collect()
    });

    bar.finish_and_clear();
    if progress::is_cancelled() {
        return Some(Err("Download cancelled".into()));
    }
    if !chunk_errors.is_empty() {
        undo_bytes(byte_sink, downloaded.load(Ordering::Relaxed));
        let failure = chunk_errors
            .iter()
            .find(|e| permanent(e) || *e == "Rate limited: retry later")
            .unwrap_or(&chunk_errors[0]);
        return Some(Err(failure.clone()));
    }
    if downloaded.load(Ordering::Relaxed) != total_len {
        return Some(Err("Segmented response length mismatch".into()));
    }

    // Validate full file before atomic publish.
    if let Err(err) = validate_and_publish(temp, dest, sha1_expected, None) {
        undo_bytes(byte_sink, total_len);
        return Some(Err(err));
    }
    record_source_ok(primary, total_len, started.elapsed());
    progress::transfer(&transfer_id, label, total_len, Some(total_len), true);
    Some(Ok(()))
}

#[allow(clippy::too_many_arguments)]
fn download_chunk(
    sources: &[String],
    file: &fs::File,
    range_start: u64,
    range_end: u64,
    total_len: u64,
    transfer_id: &str,
    label: &str,
    bar: &ProgressBar,
    downloaded: &AtomicU64,
    last_report: &Mutex<Instant>,
    byte_sink: ByteSink<'_>,
    stop: &AtomicBool,
) -> Result<(), String> {
    let expected = range_end - range_start + 1;
    let mut offset = 0u64;
    let mut last_error = String::new();

    for attempt in 0..3u32 {
        let before = offset;
        let mut delay = 0;
        for source in sources {
            if stop.load(Ordering::Acquire) {
                return Err("Range unavailable".into());
            }
            if progress::is_cancelled() {
                return Err("Download cancelled".into());
            }
            let req_start = range_start + offset;
            let header = format!("bytes={req_start}-{range_end}");
            let response = match transfer_request(source, 60).set("Range", &header).call() {
                Ok(reply) => reply,
                Err(ureq::Error::Status(status, reply)) => {
                    last_error = format!("HTTP {status}");
                    record_source_err(source, matches!(status, 429 | 503));
                    if permanent(&last_error) || status == 416 {
                        stop.store(true, Ordering::Release);
                        return Err(last_error);
                    }
                    delay = delay.max(retry_hint(&reply));
                    if delay > 60 {
                        stop.store(true, Ordering::Release);
                        return Err("Rate limited: retry later".into());
                    }
                    continue;
                }
                Err(_) => {
                    last_error = "Range transport failed".into();
                    record_source_err(source, false);
                    continue;
                }
            };
            if !valid_slice(&response, req_start, range_end, total_len) {
                stop.store(true, Ordering::Release);
                return Err("Range unavailable or inconsistent".into());
            }
            let mut reader = response.into_reader();
            let mut buf = [0u8; 65536];
            let mut failed = false;
            loop {
                if stop.load(Ordering::Acquire) {
                    return Err("Range unavailable".into());
                }
                if progress::is_cancelled() {
                    return Err("Download cancelled".into());
                }
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(count) => {
                        let remaining = (expected - offset) as usize;
                        if count > remaining {
                            last_error = "Chunk exceeded requested range".into();
                            failed = true;
                            break;
                        }
                        if !throttle_bytes(count as u64) {
                            return Err("Download cancelled".into());
                        }
                        write_all_at_offset(file, range_start + offset, &buf[..count])
                            .map_err(|e| e.to_string())?;
                        offset += count as u64;
                        let total_done =
                            downloaded.fetch_add(count as u64, Ordering::Relaxed) + count as u64;
                        if let Some(sink) = byte_sink {
                            sink.fetch_add(count as u64, Ordering::Relaxed);
                        }
                        bar.inc(count as u64);
                        if let Ok(mut last) = last_report.try_lock() {
                            if last.elapsed() >= Duration::from_millis(120) {
                                *last = Instant::now();
                                progress::transfer(
                                    transfer_id,
                                    label,
                                    total_done,
                                    Some(total_len),
                                    false,
                                );
                            }
                        }
                    }
                    Err(error) => {
                        last_error = error.to_string();
                        failed = true;
                        break;
                    }
                }
            }
            if !failed && offset == expected {
                return Ok(());
            }
            if !failed {
                last_error = "Chunk response truncated".into();
            }
        }
        if attempt + 1 < 3
            && (before == offset || delay > 0)
            && !cancellable_backoff(delay.max(1 << attempt))
        {
            return Err("Download cancelled".into());
        }
    }
    Err(last_error)
}

// ─── Single-Stream Download with Streaming SHA-1 + Range Resume ───

struct ResumeState {
    temp: tempfile::NamedTempFile,
    bytes: u64,
    total: Option<u64>,
    hasher: Option<Sha1>,
    accepts_ranges: bool,
}

#[allow(clippy::too_many_arguments)]
fn download_once(
    url: &str,
    dest: &Path,
    label: &str,
    sha1: Option<&str>,
    expected_size: Option<u64>,
    show_progress: bool,
    delay: &mut u64,
    resume: &mut Option<ResumeState>,
    byte_sink: ByteSink<'_>,
) -> Result<u64, String> {
    let can_resume = resume
        .as_ref()
        .is_some_and(|st| st.accepts_ranges && st.bytes >= RESUME_MIN_BYTES && st.total.is_some());
    let resume_from = if can_resume {
        resume.as_ref().map(|st| st.bytes).unwrap_or(0)
    } else {
        0
    };

    let mut req = transfer_request(url, 120);
    if resume_from > 0 {
        req = req.set("Range", &format!("bytes={resume_from}-"));
    }
    let response = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(status, r)) => {
            *delay = (*delay).max(retry_hint(&r));
            return Err(format!("HTTP {status}"));
        }
        Err(_) => return Err("Network transport failed".into()),
    };
    let resumed = resume_from > 0
        && resume
            .as_ref()
            .and_then(|st| st.total)
            .is_some_and(|n| valid_slice(&response, resume_from, n.saturating_sub(1), n));
    if response.status() != 200 && !resumed {
        if let Some(previous) = resume.take() {
            undo_bytes(byte_sink, previous.bytes)
        }
        return Err("Invalid partial HTTP response".into());
    }
    if !resumed
        && expected_size
            .zip(
                response
                    .header("Content-Length")
                    .and_then(|v| v.parse::<u64>().ok()),
            )
            .is_some_and(|(a, b)| a != b)
    {
        return Err("Response size differs from manifest".into());
    }

    let accepts_ranges = response
        .header("Accept-Ranges")
        .is_some_and(|v| v.to_ascii_lowercase().contains("bytes"))
        || resumed;
    let remaining_len = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok());

    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));

    let mut state = if resumed {
        let mut st = resume.take().unwrap();
        if st.total.is_none() {
            st.total = remaining_len.map(|r| resume_from + r);
        }
        st.temp
            .as_file_mut()
            .seek(SeekFrom::Start(st.bytes))
            .map_err(|e| e.to_string())?;
        st
    } else {
        // Fresh stream: discard any previous partial buffer.
        if let Some(previous) = resume.take() {
            undo_bytes(byte_sink, previous.bytes)
        }
        let temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        ResumeState {
            temp,
            bytes: 0,
            total: expected_size.or(remaining_len),
            hasher: sha1.map(|_| Sha1::new()),
            accepts_ranges,
        }
    };

    let total_expected = state.total;
    let transfer_id = dest.to_string_lossy().to_string();
    let captured = progress::capture_active();
    let bar = if show_progress && !captured && std::io::stderr().is_terminal() {
        let pb = ProgressBar::new(total_expected.unwrap_or(0));
        if total_expected.is_some() {
            if let Ok(style) = ProgressStyle::with_template(
                "  {spinner:.green} {msg} [{bar:28.cyan/blue}] {bytes}/{total_bytes} ({bytes_per_sec}, ETA {eta})",
            ) {
                pb.set_style(style.progress_chars("█▉▊▋▌▍▎▏░"));
            }
        }
        pb.set_position(state.bytes);
        pb.set_message(label.to_owned());
        pb
    } else {
        ProgressBar::hidden()
    };
    progress::transfer(&transfer_id, label, state.bytes, total_expected, false);

    let start_bytes = state.bytes;
    let copy_result = {
        let mut writer = BufWriter::with_capacity(64 * 1024, state.temp.as_file_mut());
        let res = copy_checked_hashed(
            response.into_reader(),
            &mut writer,
            start_bytes,
            total_expected,
            state.hasher.as_mut(),
            &bar,
            &transfer_id,
            label,
            byte_sink,
        );
        match res {
            Ok(total_written) => match writer.flush() {
                Ok(()) => Ok(total_written),
                Err(error) => Err((error, total_written)),
            },
            Err(err_pair) => {
                let _ = writer.flush();
                Err(err_pair)
            }
        }
    };
    bar.finish_and_clear();

    let copied = match copy_result {
        Ok(total_written) => {
            state.bytes = total_written;
            total_written
        }
        Err((error, partial_written)) => {
            state.bytes = partial_written;
            // Keep partial temp file for Range resume if enough progress was made
            // and the error was a transient stream interruption (not cancellation).
            if !progress::is_cancelled()
                && state.accepts_ranges
                && state.bytes >= RESUME_MIN_BYTES
                && state.total.is_some_and(|t| state.bytes < t)
            {
                *resume = Some(state);
            } else {
                undo_bytes(byte_sink, state.bytes)
            }
            return Err(error.to_string());
        }
    };

    if copied == 0 {
        return Err("Empty response body".into());
    }

    let computed_sha1 = state.hasher.map(|h| format!("{:x}", h.finalize()));
    if let Err(error) = validate_and_publish(state.temp, dest, sha1, computed_sha1.as_deref()) {
        undo_bytes(byte_sink, copied);
        return Err(error);
    }
    progress::transfer(&transfer_id, label, copied, Some(copied), true);
    Ok(copied.saturating_sub(start_bytes))
}

fn validate_and_publish(
    temp: tempfile::NamedTempFile,
    dest: &Path,
    sha1_expected: Option<&str>,
    precomputed_sha1: Option<&str>,
) -> Result<(), String> {
    // Do not fsync every asset. Thousands of tiny files are renamed into
    // place atomically; paying a disk barrier per file dominates runtime
    // (especially on Windows). Large game files have their own hash check.
    if let Some(expected) = sha1_expected {
        let actual = match precomputed_sha1 {
            Some(digest) => digest.to_string(),
            None => util::sha1_file(temp.path()).map_err(|e| e.to_string())?,
        };
        if !actual.eq_ignore_ascii_case(expected) {
            return Err("SHA-1 mismatch".into());
        }
    } else if matches!(
        dest.extension().and_then(|v| v.to_str()),
        Some("jar" | "zip")
    ) {
        if !util::is_jar_intact(temp.path()) {
            return Err("Invalid ZIP/JAR archive".into());
        }
    } else if dest.extension().is_some_and(|e| e == "json") {
        let data = fs::read(temp.path()).map_err(|e| e.to_string())?;
        serde_json::from_slice::<serde_json::Value>(&data)
            .map_err(|e| format!("Invalid JSON: {e}"))?;
    }
    temp.persist(dest).map_err(|e| e.error.to_string())?;
    // The temp file was just verified; record that state so the next run
    // does not re-hash the whole cache.
    match sha1_expected {
        Some(expected) => crate::verify::record(dest, expected),
        None => {
            if let Some(marker) = match dest.extension().and_then(|v| v.to_str()) {
                Some("jar" | "zip") => Some(crate::verify::ZIP_MARKER),
                Some("json") => Some(crate::verify::JSON_MARKER),
                _ => None,
            } {
                crate::verify::record(dest, marker);
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn copy_checked_hashed(
    mut reader: impl Read,
    mut writer: impl Write,
    initial_bytes: u64,
    expected_total: Option<u64>,
    mut hasher: Option<&mut Sha1>,
    bar: &ProgressBar,
    transfer_id: &str,
    label: &str,
    byte_sink: ByteSink<'_>,
) -> Result<u64, (std::io::Error, u64)> {
    let mut bytes = initial_bytes;
    let mut next_report = bytes;
    let mut buf = [0u8; 65536];
    loop {
        if progress::is_cancelled() {
            return Err((
                std::io::Error::new(std::io::ErrorKind::Interrupted, "Cancelled"),
                bytes,
            ));
        }
        let count = reader.read(&mut buf).map_err(|e| (e, bytes))?;
        if count == 0 {
            break;
        }
        if expected_total.is_some_and(|n| bytes.saturating_add(count as u64) > n) {
            return Err((
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Exceeded advertised response length",
                ),
                bytes,
            ));
        }
        if !throttle_bytes(count as u64) {
            return Err((
                std::io::Error::new(std::io::ErrorKind::Interrupted, "Cancelled"),
                bytes,
            ));
        }
        let slice = &buf[..count];
        writer.write_all(slice).map_err(|e| (e, bytes))?;
        if let Some(h) = hasher.as_deref_mut() {
            h.update(slice);
        }
        bytes += count as u64;
        if let Some(sink) = byte_sink {
            sink.fetch_add(count as u64, Ordering::Relaxed);
        }
        bar.inc(count as u64);
        if bytes >= next_report {
            progress::transfer(transfer_id, label, bytes, expected_total, false);
            next_report = bytes.saturating_add(524_288);
        }
    }
    if expected_total.is_some_and(|n| n != bytes) {
        return Err((
            std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "Response length mismatch",
            ),
            bytes,
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
fn copy_checked(
    reader: impl Read,
    writer: impl Write,
    expected: Option<u64>,
    bar: &ProgressBar,
    transfer_id: &str,
    label: &str,
) -> std::io::Result<u64> {
    copy_checked_hashed(
        reader,
        writer,
        0,
        expected,
        None,
        bar,
        transfer_id,
        label,
        None,
    )
    .map_err(|(err, _)| err)
}

// ─── Unified Adaptive Batch Download Engine ───────────────────────

#[derive(Clone, Debug)]
pub struct BatchItem {
    pub url: String,
    pub fallback_urls: Vec<String>,
    pub dest: PathBuf,
    pub label: String,
    pub sha1: Option<String>,
    pub expected_size: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct BatchOptions {
    pub stage_label: String,
    pub max_workers: usize,
    pub prefer_mirror: bool,
    pub max_retries: u32,
    pub show_cli_progress: bool,
}

impl BatchOptions {
    pub fn new(stage_label: impl Into<String>, max_workers: usize) -> Self {
        Self {
            stage_label: stage_label.into(),
            max_workers: max_workers.clamp(1, 64),
            prefer_mirror: false,
            max_retries: 3,
            show_cli_progress: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct BatchReport {
    pub total: usize,
    pub cached: usize,
    pub downloaded: usize,
    pub bytes: u64,
    pub retries: usize,
}

/// AIMD concurrency gate: starts at `max_limit`, halves on rate-limiting or
/// connection resets, and ramps back up smoothly on consecutive successes.
struct AdaptiveGate {
    state: Mutex<(usize, usize, u32)>, // (active, current_limit, ok_streak)
    max_limit: usize,
    cvar: Condvar,
}

struct GatePermit<'a> {
    gate: &'a AdaptiveGate,
}

impl AdaptiveGate {
    fn new(max_limit: usize) -> Self {
        let cap = max_limit.max(1);
        Self {
            state: Mutex::new((0, cap, 0)),
            max_limit: cap,
            cvar: Condvar::new(),
        }
    }

    fn acquire(&self) -> Option<GatePermit<'_>> {
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        while guard.0 >= guard.1 {
            if progress::is_cancelled() {
                return None;
            }
            let (g, _) = self
                .cvar
                .wait_timeout(guard, Duration::from_millis(80))
                .unwrap_or_else(|p| p.into_inner());
            guard = g;
        }
        if progress::is_cancelled() {
            return None;
        }
        guard.0 += 1;
        Some(GatePermit { gate: self })
    }

    fn on_success(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        guard.2 = guard.2.saturating_add(1);
        if guard.2 >= 8 && guard.1 < self.max_limit {
            guard.1 = (guard.1 + 1).min(self.max_limit);
            guard.2 = 0;
            self.cvar.notify_one();
        }
    }

    fn on_throttle(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        guard.2 = 0;
        let floor = 2.min(self.max_limit);
        let halved = (guard.1 / 2).max(floor);
        if halved < guard.1 {
            guard.1 = halved;
        }
    }

    fn active(&self) -> usize {
        self.state.lock().map(|g| g.0).unwrap_or(0)
    }
}

impl Drop for GatePermit<'_> {
    fn drop(&mut self) {
        let mut guard = self.gate.state.lock().unwrap_or_else(|p| p.into_inner());
        guard.0 = guard.0.saturating_sub(1);
        self.gate.cvar.notify_one();
    }
}

/// Download a batch of files with:
/// 1. Parallel cache/verify pre-filtering (zero unnecessary network traffic)
/// 2. LPT (Largest-First) scheduling to eliminate tail-latency stragglers
/// 3. Deduplicated parent-directory pre-creation
/// 4. AIMD adaptive concurrency throttling + automatic mirror failover
/// 5. Real-time CLI (`indicatif`) and TUI (`progress::batch`) telemetry
/// 6. Dedicated low-concurrency straggler retry pass before failing
pub fn download_batch(items: Vec<BatchItem>, options: BatchOptions) -> Result<BatchReport, String> {
    let (report, _) = download_batch_inner(items, options, false)?;
    Ok(report)
}

/// Best-effort batch download that still returns all succeeded files alongside
/// any permanently failed items (useful for CurseForge modpacks where a handful
/// of third-party files may be distribution-blocked by their author).
pub fn download_batch_partial(
    items: Vec<BatchItem>,
    options: BatchOptions,
) -> Result<(BatchReport, Vec<(BatchItem, String)>), String> {
    download_batch_inner(items, options, true)
}

fn download_batch_inner(
    items: Vec<BatchItem>,
    options: BatchOptions,
    allow_partial: bool,
) -> Result<(BatchReport, Vec<(BatchItem, String)>), String> {
    let total = items.len();
    if total == 0 {
        return Ok((BatchReport::default(), Vec::new()));
    }

    // Step 1: Parallel pre-filter using the verification cache and SHA-1 fallback.
    let mut missing: Vec<BatchItem> = items
        .into_par_iter()
        .filter(|item| !cache_matches(&item.dest, item.sha1.as_deref(), item.expected_size))
        .collect();
    let cached = total - missing.len();
    if missing.is_empty() {
        return Ok((
            BatchReport {
                total,
                cached,
                downloaded: 0,
                bytes: 0,
                retries: 0,
            },
            Vec::new(),
        ));
    }

    // Step 2: LPT scheduling — start the largest files first.
    missing.sort_by(|a, b| {
        b.expected_size
            .unwrap_or(0)
            .cmp(&a.expected_size.unwrap_or(0))
            .then_with(|| a.label.cmp(&b.label))
    });

    // Step 3: Pre-create unique parent directories once instead of hammering
    // `create_dir_all` inside thousands of worker tasks.
    let mut parents = HashSet::new();
    for item in &missing {
        if let Some(parent) = item.dest.parent().filter(|p| !p.as_os_str().is_empty()) {
            if parents.insert(parent.to_path_buf()) {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
            }
        }
    }

    let missing_total = missing.len();
    let total_expected_bytes: u64 = missing
        .iter()
        .map(|item| item.expected_size.unwrap_or(0))
        .sum();
    let source_name = if options.prefer_mirror || get_source_mode() == SourceMode::BmclApi {
        "BMCLAPI"
    } else if get_source_mode() == SourceMode::Official {
        "Official"
    } else {
        missing
            .first()
            .map(|item| source_label_for_url(&item.url))
            .unwrap_or("Auto")
    };

    let show_bar =
        options.show_cli_progress && !progress::capture_active() && std::io::stderr().is_terminal();
    let bar = if show_bar {
        let pb = if total_expected_bytes > 0 {
            let pb = ProgressBar::new(total_expected_bytes);
            if let Ok(style) = ProgressStyle::with_template(
                "  {spinner:.green} {msg} [{bar:26.cyan/blue}] {prefix} · {bytes}/{total_bytes} ({bytes_per_sec}, ETA {eta})",
            ) {
                pb.set_style(style.progress_chars("█▉▊▋▌▍▎▏░"));
            }
            pb
        } else {
            let pb = ProgressBar::new(missing_total as u64);
            if let Ok(style) = ProgressStyle::with_template(
                "  {spinner:.green} {msg} [{bar:26.cyan/blue}] {pos}/{len} ({per_sec}, ETA {eta})",
            ) {
                pb.set_style(style.progress_chars("█▉▊▋▌▍▎▏░"));
            }
            pb
        };
        pb.set_message(format!("{} ({source_name})", options.stage_label));
        pb.set_prefix(format!("0/{missing_total}"));
        pb
    } else {
        ProgressBar::hidden()
    };

    let done_files = AtomicUsize::new(0);
    let done_bytes = AtomicU64::new(0);
    let retry_count = AtomicUsize::new(0);
    let last_emit = Mutex::new(Instant::now() - Duration::from_secs(1));
    let gate = Arc::new(AdaptiveGate::new(options.max_workers));
    let has_large = missing.iter().any(|item| {
        item.expected_size
            .is_some_and(|s| s >= CHUNK_THRESHOLD_BYTES)
    });

    progress::batch(progress::BatchEvent {
        label: options.stage_label.clone(),
        done_files: 0,
        total_files: missing_total,
        done_bytes: 0,
        total_bytes: total_expected_bytes,
        active_workers: 0,
        source: source_name.to_string(),
        chunked: has_large && CHUNKED_ENABLED.load(Ordering::Relaxed),
        retries: 0,
    });

    let emit_progress = |force: bool| {
        let df = done_files.load(Ordering::Relaxed);
        let db = done_bytes.load(Ordering::Relaxed);
        if show_bar {
            if total_expected_bytes > 0 {
                bar.set_position(db.min(total_expected_bytes));
                bar.set_prefix(format!("{df}/{missing_total}"));
            } else {
                bar.set_position(df as u64);
            }
        }
        let should_send = force
            || last_emit.try_lock().is_ok_and(|mut last| {
                if last.elapsed() >= Duration::from_millis(100) {
                    *last = Instant::now();
                    true
                } else {
                    false
                }
            });
        if should_send {
            progress::batch(progress::BatchEvent {
                label: options.stage_label.clone(),
                done_files: df,
                total_files: missing_total,
                done_bytes: db,
                total_bytes: total_expected_bytes,
                active_workers: gate.active(),
                source: source_name.to_string(),
                chunked: has_large && CHUNKED_ENABLED.load(Ordering::Relaxed),
                retries: retry_count.load(Ordering::Relaxed),
            });
        }
    };

    // Feed items from a FIFO work queue so LPT order is respected across worker
    // threads (rayon's default work-stealing splits slices evenly, which would
    // otherwise push half the large items to the back of a worker's deque).
    let queue = Mutex::new(VecDeque::from(missing));
    let stragglers: Mutex<Vec<(BatchItem, String)>> = Mutex::new(Vec::new());
    let worker_count = options.max_workers.min(missing_total).max(1);

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(worker_count)
        .build()
        .map_err(|e| e.to_string())?;

    pool.install(|| {
        (0..worker_count).into_par_iter().for_each(|_| loop {
            if progress::is_cancelled() {
                break;
            }
            let item = {
                let mut q = queue.lock().unwrap_or_else(|p| p.into_inner());
                q.pop_front()
            };
            let Some(item) = item else {
                break;
            };
            let Some(_permit) = gate.acquire() else {
                break;
            };
            let res = download_file_inner(
                &item.url,
                &item.fallback_urls,
                &item.dest,
                &item.label,
                item.sha1.as_deref(),
                item.expected_size,
                options.max_retries,
                false,
                options.prefer_mirror,
                Some(&done_bytes),
            );
            match res {
                Ok(()) => {
                    gate.on_success();
                    done_files.fetch_add(1, Ordering::Relaxed);
                }
                Err(error) => {
                    if progress::is_cancelled() {
                        break;
                    }
                    if error.contains("429")
                        || error.contains("503")
                        || error.contains("reset")
                        || error.contains("timed out")
                    {
                        gate.on_throttle();
                    }
                    retry_count.fetch_add(1, Ordering::Relaxed);
                    stragglers
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push((item, error));
                }
            }
            emit_progress(false);
        });
    });

    if progress::is_cancelled() {
        bar.finish_and_clear();
        return Err("Download cancelled".into());
    }

    // Step 4: Gentle straggler retry pass (flips mirror preference in Auto mode).
    let failed = stragglers.into_inner().unwrap_or_default();
    let mut hard_failures: Vec<(BatchItem, String)> = Vec::new();
    if !failed.is_empty() {
        let mut hard_errors = Vec::new();
        let flipped_mirror = if get_source_mode() == SourceMode::Auto {
            !options.prefer_mirror
        } else {
            options.prefer_mirror
        };
        for (item, first_err) in failed {
            if permanent(first_err.rsplit(": ").next().unwrap_or(""))
                || first_err == "Rate limited: retry later"
            {
                hard_errors.push(first_err.clone());
                hard_failures.push((item, first_err));
                continue;
            }
            if progress::is_cancelled() {
                bar.finish_and_clear();
                return Err("Download cancelled".into());
            }
            retry_count.fetch_add(1, Ordering::Relaxed);
            match download_file_inner(
                &item.url,
                &item.fallback_urls,
                &item.dest,
                &item.label,
                item.sha1.as_deref(),
                item.expected_size,
                options.max_retries.max(3),
                false,
                flipped_mirror,
                Some(&done_bytes),
            ) {
                Ok(()) => {
                    done_files.fetch_add(1, Ordering::Relaxed);
                    emit_progress(false);
                }
                Err(second_err) => {
                    let msg = format!("{}: {first_err}; retry: {second_err}", item.label);
                    hard_errors.push(msg.clone());
                    hard_failures.push((item, msg));
                }
            }
        }
        if !hard_errors.is_empty() && !allow_partial {
            bar.finish_and_clear();
            return Err(format!(
                "{} file(s) failed in {}; first error: {}",
                hard_errors.len(),
                options.stage_label,
                hard_errors[0]
            ));
        }
    }

    emit_progress(true);
    bar.finish_and_clear();
    crate::verify::flush();

    Ok((
        BatchReport {
            total,
            cached,
            downloaded: done_files.load(Ordering::Relaxed),
            bytes: done_bytes.load(Ordering::Relaxed),
            retries: retry_count.load(Ordering::Relaxed),
        },
        hard_failures,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn server(response: &'static [u8]) -> (String, std::thread::JoinHandle<()>) {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", socket.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = socket.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            stream.write_all(response).unwrap();
        });
        (url, handle)
    }

    #[test]
    fn sources_respect_overrides_and_origin() {
        let url = "https://piston-data.mojang.com/v1/objects/a/client.jar";
        assert_eq!(source_urls(url, SourceMode::Official), vec![url]);
        assert_eq!(source_urls(url, SourceMode::Auto).len(), 2);
        assert!(source_urls(url, SourceMode::BmclApi)[0]
            .starts_with("https://bmclapi2.bangbang93.com/"));
        assert_eq!(
            mirror_url("https://maven.neoforged.net/releases/net/neoforged/neoforge/21.4/neoforge-21.4-installer.jar"),
            "https://bmclapi2.bangbang93.com/maven/net/neoforged/neoforge/21.4/neoforge-21.4-installer.jar"
        );
        for url in [
            "https://libraries.minecraft.net.evil.test/a",
            "https://example.org/?url=https://libraries.minecraft.net",
            "https://login.live.com/oauth20_token.srf",
        ] {
            assert_eq!(mirror_url(url), url);
        }
    }

    #[test]
    fn asset_source_order_prefers_the_mirror_only_in_auto_mode() {
        let url = "https://resources.download.minecraft.net/aa/bb";
        let auto = download_sources(url, SourceMode::Auto, true);
        assert_eq!(auto.len(), 2);
        assert!(auto[0].starts_with("https://bmclapi2.bangbang93.com/assets/"));
        assert_eq!(auto[1], url);
        let normal = download_sources(url, SourceMode::Auto, false);
        assert_eq!(normal, vec![url.to_string(), auto[0].clone()]);
        assert_eq!(
            download_sources(url, SourceMode::Official, true),
            vec![url.to_string()]
        );
    }

    #[test]
    fn status_codes_are_not_replaced_with_zero() {
        let (url, handle) = server(
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\noops",
        );
        assert_eq!(
            http_request_no_mirror("GET", &url, None, None, None, 3, 1).unwrap(),
            (503, b"oops".to_vec())
        );
        handle.join().unwrap();
    }

    #[test]
    fn failed_download_preserves_existing_file_and_cleans_temp() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("asset");
        fs::write(&dest, b"old").unwrap();
        let (url, handle) =
            server(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\nConnection: close\r\n\r\nshort");
        assert!(download_file(&url, &dest, "test", None, 1, false).is_err());
        handle.join().unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn verifies_checksum_and_reuses_verified_cache() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("asset");
        let hash = "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d";
        let (url, handle) =
            server(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello");
        download_file(&url, &dest, "", Some(hash), 1, false).unwrap();
        handle.join().unwrap();
        download_file("http://127.0.0.1:1", &dest, "", Some(hash), 1, false).unwrap();
    }

    #[test]
    fn rejects_bad_checksum_without_publishing() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("asset");
        let (url, handle) =
            server(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello");
        assert!(download_file(
            &url,
            &dest,
            "",
            Some("0000000000000000000000000000000000000000"),
            1,
            false
        )
        .is_err());
        handle.join().unwrap();
        assert!(!dest.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn read_and_write_errors_are_propagated() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("disk full"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert!(copy_checked(
            &b"hello"[..],
            Broken,
            None,
            &ProgressBar::hidden(),
            "id",
            "test"
        )
        .is_err());
        assert!(copy_checked(
            &b"short"[..],
            Vec::new(),
            Some(20),
            &ProgressBar::hidden(),
            "id",
            "test"
        )
        .is_err());
        assert!(download_file("invalid", Path::new("unused"), "", None, 0, false).is_err());
    }

    #[test]
    fn parses_speed_limits() {
        assert_eq!(parse_speed_limit("0").unwrap(), 0);
        assert_eq!(parse_speed_limit("unlimited").unwrap(), 0);
        assert_eq!(parse_speed_limit("5M").unwrap(), 5 * 1024 * 1024);
        assert_eq!(parse_speed_limit("500K").unwrap(), 500 * 1024);
        assert_eq!(parse_speed_limit("2.5MB/s").unwrap(), 2_621_440);
        assert!(parse_speed_limit("bogus").is_err());
        assert!(parse_speed_limit("-5M").is_err());
    }

    #[test]
    fn segmented_parallel_range_download_reassembles_and_verifies_sha1() {
        // 3 MiB payload served over HTTP Range requests (HEAD + N x 206).
        let payload: Vec<u8> = (0..(3 * 1024 * 1024))
            .map(|i| ((i * 31 + 7) & 0xFF) as u8)
            .collect();
        let expected_sha1 = format!("{:x}", Sha1::digest(&payload));
        let payload = Arc::new(payload);

        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/big.bin", socket.local_addr().unwrap());
        let data = payload.clone();
        let handle = std::thread::spawn(move || {
            // A known 3 MiB payload uses exactly two ranges without HEAD.
            socket.set_nonblocking(false).unwrap();
            let mut served = 0usize;
            while served < 2 {
                let Ok((mut stream, _)) = socket.accept() else {
                    break;
                };
                served += 1;
                let data = data.clone();
                std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut req = Vec::new();
                    let mut byte = [0u8; 1];
                    while !req.ends_with(b"\r\n\r\n") && req.len() < 8192 {
                        if stream.read_exact(&mut byte).is_err() {
                            return;
                        }
                        req.push(byte[0]);
                    }
                    let text = String::from_utf8_lossy(&req);
                    if text.starts_with("HEAD ") {
                        let hdr = format!(
                            "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                    } else if let Some(range_line) = text
                        .lines()
                        .find(|line| line.to_ascii_lowercase().starts_with("range:"))
                    {
                        let spec = range_line
                            .split_once("bytes=")
                            .map(|(_, v)| v.trim())
                            .unwrap_or("0-0");
                        let (s, e) = spec.split_once('-').unwrap_or(("0", "0"));
                        let start: usize = s.parse().unwrap_or(0);
                        let end: usize = e.parse().unwrap_or(data.len() - 1).min(data.len() - 1);
                        let slice = &data[start..=end];
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len(),
                            slice.len()
                        );
                        let _ = stream.write_all(hdr.as_bytes());
                        let _ = stream.write_all(slice);
                    }
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("big.bin");
        let sources = vec![url.clone()];
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap();
        let res = pool
            .install(|| {
                try_download_segmented(
                    &sources,
                    &dest,
                    "big.bin",
                    Some(&expected_sha1),
                    Some(payload.len() as u64),
                    false,
                    1024 * 1024, // lower threshold for test speed
                    None,
                )
            })
            .expect("segmented path should engage");
        assert!(res.is_ok(), "segmented download failed: {res:?}");
        assert_eq!(fs::read(&dest).unwrap(), *payload);
        handle.join().unwrap();
    }

    #[test]
    fn batch_downloader_skips_cached_and_downloads_missing() {
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = socket.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = socket.accept().unwrap();
                let mut req = Vec::new();
                let mut byte = [0u8; 1];
                while !req.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut byte).unwrap();
                    req.push(byte[0]);
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
                );
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let hash = "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d";
        let cached_dest = dir.path().join("a/cached.bin");
        fs::create_dir_all(cached_dest.parent().unwrap()).unwrap();
        fs::write(&cached_dest, b"hello").unwrap();

        let items = vec![
            BatchItem {
                url: format!("http://{addr}/1"),
                fallback_urls: vec![],
                dest: cached_dest,
                label: "cached".into(),
                sha1: Some(hash.into()),
                expected_size: Some(5),
            },
            BatchItem {
                url: format!("http://{addr}/2"),
                fallback_urls: vec![],
                dest: dir.path().join("b/m1.bin"),
                label: "m1".into(),
                sha1: Some(hash.into()),
                expected_size: Some(5),
            },
            BatchItem {
                url: format!("http://{addr}/3"),
                fallback_urls: vec![],
                dest: dir.path().join("c/m2.bin"),
                label: "m2".into(),
                sha1: Some(hash.into()),
                expected_size: Some(5),
            },
        ];

        let report = download_batch(items, BatchOptions::new("Test batch", 2)).unwrap();
        handle.join().unwrap();
        assert_eq!(report.total, 3);
        assert_eq!(report.cached, 1);
        assert_eq!(report.downloaded, 2);
        assert_eq!(fs::read(dir.path().join("b/m1.bin")).unwrap(), b"hello");
        assert_eq!(fs::read(dir.path().join("c/m2.bin")).unwrap(), b"hello");
    }

    #[test]
    fn adaptive_gate_throttles_and_recovers() {
        let gate = AdaptiveGate::new(8);
        gate.on_throttle();
        assert_eq!(gate.state.lock().unwrap().1, 4);
        gate.on_throttle();
        assert_eq!(gate.state.lock().unwrap().1, 2);
        for _ in 0..8 {
            gate.on_success();
        }
        assert_eq!(gate.state.lock().unwrap().1, 3);
    }

    #[test]
    fn no_proxy_respects_domains_ports_and_loopback() {
        assert!(bypass_proxy("http://127.0.0.1:8080/", ""));
        assert!(bypass_proxy("http://[::1]:8080/", ""));
        assert!(bypass_proxy("https://a.example.org", "example.org:443"));
        assert!(!bypass_proxy("https://notexample.org", "example.org"));
        assert!(!bypass_proxy("https://example.org", "example.org:8080"));
        assert_eq!(asset_worker_count(1, false), 2);
    }
    #[test]
    fn fallback_mirror_does_not_publish_bad_primary() {
        let (primary, h1) =
            server(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nbad");
        let (fallback, h2) =
            server(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nyes");
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("fixture.bin");
        let done = AtomicU64::new(0);
        download_file_inner(
            &primary,
            &[fallback],
            &dest,
            "test",
            Some(&format!("{:x}", Sha1::digest(b"yes"))),
            Some(3),
            1,
            false,
            false,
            Some(&done),
        )
        .unwrap();
        assert_eq!(fs::read(dest).unwrap(), b"yes");
        assert_eq!(done.load(Ordering::Relaxed), 3);
        h1.join().unwrap();
        h2.join().unwrap();
    }
}
