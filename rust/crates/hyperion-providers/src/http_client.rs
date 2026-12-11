//! Shared HTTP execution with retries, backoff, and an overall timeout.
//!
//! Retries cover 429, 5xx (opt-in for generic targets), timeouts and
//! connect errors. Bodies and headers (which may carry secrets) are never
//! logged; only the attempt number and status go to the `warn` log.
//!
//! Egress is enforced twice: the client carries a custom DNS resolver so a
//! rebinding domain cannot land on a blocked address, and every URL is
//! checked for IP literals before sending. Redirects are disabled: agent
//! endpoints must not bounce secret headers to another host.
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::Url;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::redirect::Policy;

use crate::error::ProviderError;

/// A completed upstream response. `body` is the raw bytes; callers decode.
#[derive(Debug, Clone)]
pub struct SentResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

/// Egress rules for outbound target and judge traffic, built by the caller.
#[derive(Debug, Clone)]
pub struct EgressPolicy {
    /// Self-hosted users legitimately target private-network agents.
    pub allow_private_networks: bool,
    /// Cap on streamed response bodies.
    pub max_body_bytes: usize,
}

impl Default for EgressPolicy {
    fn default() -> Self {
        Self {
            allow_private_networks: true,
            max_body_bytes: 10 * 1024 * 1024,
        }
    }
}

/// `fd00:ec2::254` (the AWS IPv6 metadata address), always blocked.
const METADATA_V6: Ipv6Addr = Ipv6Addr::new(0xFD00, 0x0EC2, 0, 0, 0, 0, 0, 0x0254);
/// `100.100.100.200` (the Alibaba metadata address).
const METADATA_V4_SINGLE: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 200);

impl EgressPolicy {
    /// The rule name that blocks `ip`, or `None` when the address is allowed.
    /// The returned names are stable: blocked errors quote them, never an IP.
    fn blocked_rule(&self, ip: &IpAddr) -> Option<&'static str> {
        match ip {
            IpAddr::V4(v4) => {
                let bits = u32::from(*v4);
                // The whole /16, not just the 169.254.0.0/20 slice: the cloud
                // metadata address 169.254.169.254 lives outside that slice.
                if bits & 0xFFFF_0000 == 0xA9FE_0000 {
                    return Some("link-local");
                }
                if *v4 == METADATA_V4_SINGLE {
                    return Some("cloud-metadata");
                }
                if self.allow_private_networks {
                    return None;
                }
                if v4.is_loopback() {
                    return Some("loopback");
                }
                if bits & 0xFF00_0000 == 0x0A00_0000
                    || bits & 0xFFF0_0000 == 0xAC10_0000
                    || bits & 0xFFFF_0000 == 0xC0A8_0000
                {
                    return Some("private");
                }
                if bits & 0xFFC0_0000 == 0x6440_0000 {
                    return Some("cgnat");
                }
                if v4.is_unspecified() {
                    return Some("unspecified");
                }
                if v4.is_multicast() {
                    return Some("multicast");
                }
                None
            }
            IpAddr::V6(v6) => {
                let seg = v6.segments();
                if seg[0] & 0xFFC0 == 0xFE80 || *v6 == METADATA_V6 {
                    return Some("link-local");
                }
                if !self.allow_private_networks {
                    // Loopback is only blocked here so IPv4 and IPv6 agree:
                    // self-hosted users may target an agent on the local host.
                    if v6.is_loopback() {
                        return Some("loopback");
                    }
                    if seg[0] & 0xFE00 == 0xFC00 {
                        return Some("unique-local");
                    }
                    if v6.is_unspecified() {
                        return Some("unspecified");
                    }
                    if v6.is_multicast() {
                        return Some("multicast");
                    }
                }
                // IPv4-in-IPv6 (e.g. ::ffff:169.254.0.1): check the v4 view.
                if let Some(v4) = v6.to_ipv4_mapped() {
                    return self.blocked_rule(&IpAddr::V4(v4));
                }
                None
            }
        }
    }

    /// Host names that only reach a private network or the local machine. They are refused
    /// unless private networks are allowed, the same switch that unblocks their IPs; the name
    /// list is here so a caller never keeps a second copy of it.
    fn blocked_host(&self, host: &str) -> Option<&'static str> {
        if self.allow_private_networks {
            return None;
        }
        // `url` lower-cases and keeps the trailing dot of a fully qualified name.
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if host == "localhost" || host.ends_with(".localhost") {
            return Some("loopback");
        }
        if host == "metadata.google.internal" {
            return Some("cloud-metadata");
        }
        if host.ends_with(".local") || host.ends_with(".internal") {
            return Some("private");
        }
        None
    }

    /// Rejects non-http(s) URLs, IP-literal URLs on blocked addresses, and host names that only
    /// resolve inside a private network.
    pub fn check_url(&self, url: &str) -> Result<(), ProviderError> {
        let parsed = Url::parse(url)
            .map_err(|_| ProviderError::Config("target URL is not valid".to_string()))?;
        match parsed.scheme() {
            "http" | "https" => {}
            _ => {
                return Err(ProviderError::Config(
                    "target URL scheme must be http or https".to_string(),
                ));
            }
        }
        let raw_host = parsed.host_str().unwrap_or("");
        // `url` serialises an IPv6 literal with its brackets.
        let host = raw_host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(raw_host);
        // Hosts that are IP literals must pass the egress rules; other domain names are checked
        // after DNS resolution as well, and against the private name list right here.
        if let Ok(ip) = host.parse::<IpAddr>()
            && let Some(rule) = self.blocked_rule(&ip)
        {
            return Err(ProviderError::Config(format!(
                "egress blocked by {rule} rule"
            )));
        }
        if let Some(rule) = self.blocked_host(host) {
            return Err(ProviderError::Config(format!(
                "egress blocked by {rule} rule"
            )));
        }
        Ok(())
    }

    /// Checks the addresses a hostname resolved to (DNS defence).
    fn check_addrs(&self, addrs: &[SocketAddr]) -> Result<(), String> {
        for addr in addrs {
            if let Some(rule) = self.blocked_rule(&addr.ip()) {
                return Err(format!("egress blocked by {rule} rule"));
            }
        }
        Ok(())
    }
}

/// DNS resolver that enforces the egress policy, so a domain resolving to a
/// blocked address cannot slip through.
#[derive(Debug, Clone)]
struct EgressResolver {
    policy: Arc<EgressPolicy>,
}

impl Resolve for EgressResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let policy = Arc::clone(&self.policy);
        let host = name.as_str().to_string();
        Box::pin(async move {
            let stream = tokio::net::lookup_host((host.as_str(), 0_u16))
                .await
                .map_err(|err| {
                    Box::<dyn std::error::Error + Send + Sync>::from(std::io::Error::other(
                        err.to_string(),
                    ))
                })?;
            // Resolve may be consulted per request; materialise once to check.
            let addrs: Vec<SocketAddr> = stream.collect();
            policy.check_addrs(&addrs).map_err(|msg| {
                Box::<dyn std::error::Error + Send + Sync>::from(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    msg,
                ))
            })?;
            let iter = addrs.into_iter().map(|addr| SocketAddr::new(addr.ip(), 0));
            Ok(Box::new(iter) as Addrs)
        })
    }
}

/// Builds the client for targets and judges: no redirects, egress-checked DNS.
pub fn build_client(policy: &EgressPolicy) -> Result<reqwest::Client, ProviderError> {
    reqwest::Client::builder()
        .redirect(Policy::none())
        .dns_resolver(EgressResolver {
            policy: Arc::new(policy.clone()),
        })
        .build()
        .map_err(|_| ProviderError::Config("could not build HTTP client".to_string()))
}

/// True when the egress resolver refused a name, not when the network dropped the call. The
/// resolver reports a refusal as an `io::Error` of kind `PermissionDenied` on the error's source
/// chain; the chain is inspected by type, never by its text. Both the webhook and the alert handler
/// classify a call this way, so the rule is written once.
#[must_use]
pub fn is_egress_refusal(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = error.source();
    while let Some(current) = source {
        if let Some(io) = current.downcast_ref::<std::io::Error>() {
            return io.kind() == std::io::ErrorKind::PermissionDenied;
        }
        source = current.source();
    }
    false
}

const MAX_ATTEMPTS: u32 = 3;
const BACKOFF_MS: [u64; 3] = [250, 1_000, 4_000];
const RETRY_AFTER_CAP_MS: u64 = 60_000;

/// A runner binding a client and its egress policy for one send loop.
pub struct Runner<'a> {
    client: &'a reqwest::Client,
    policy: &'a EgressPolicy,
}

impl<'a> Runner<'a> {
    #[must_use]
    pub fn new(client: &'a reqwest::Client, policy: &'a EgressPolicy) -> Self {
        Self { client, policy }
    }

    /// Sends one request with retries.
    ///
    /// Retries retryable outcomes (429, 5xx when `retry_on_5xx`, timeouts and
    /// connect errors) up to `MAX_ATTEMPTS` total sends with exponential backoff
    /// (250 ms, 1 s, 4 s, ±20% jitter), honouring `Retry-After` seconds capped at
    /// 60 s (HTTP-date form is parsed as a delay from now, capped the same way;
    /// anything unparseable falls back to exponential backoff). A non-retryable
    /// status — including any 3xx, since redirects are off — returns `Upstream`
    /// immediately. The whole operation is bounded by `timeout_ms`, and response
    /// bodies are streamed with a cap of `policy.max_body_bytes`.
    pub async fn execute_with_retries(
        &self,
        method: &str,
        url: &str,
        headers: &BTreeMap<String, String>,
        body: Option<&serde_json::Value>,
        timeout_ms: u64,
        retry_on_5xx: bool,
    ) -> Result<SentResponse, ProviderError> {
        let client = self.client;
        let policy = self.policy;
        policy.check_url(url)?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut attempt: u32 = 0;
        loop {
            attempt += 1;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ProviderError::Timeout);
            }
            let mut req = client.request(
                reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::POST),
                url,
            );
            for (name, value) in headers {
                req = req.header(name, value);
            }
            if let Some(payload) = body {
                req = req.json(payload);
            }
            let send_result = tokio::time::timeout(remaining, req.send()).await;
            let response = match send_result {
                Err(_) => {
                    if attempt < MAX_ATTEMPTS {
                        backoff(attempt, None, deadline).await;
                        continue;
                    }
                    return Err(ProviderError::Timeout);
                }
                Ok(Err(err)) => {
                    if err.is_timeout() {
                        if attempt < MAX_ATTEMPTS {
                            backoff(attempt, None, deadline).await;
                            continue;
                        }
                        return Err(ProviderError::Timeout);
                    }
                    // Only connect failures (refused/reset) may succeed on retry;
                    // TLS, builder and everything else cannot.
                    if err.is_connect() && attempt < MAX_ATTEMPTS {
                        tracing::warn!(
                            attempt = attempt,
                            "retrying upstream request after connect error"
                        );
                        backoff(attempt, None, deadline).await;
                        continue;
                    }
                    return Err(ProviderError::Network(err.without_url()));
                }
                Ok(Ok(r)) => r,
            };
            let status = response.status().as_u16();
            let mut response_headers = BTreeMap::new();
            for (name, value) in response.headers().iter() {
                if let Ok(s) = value.to_str() {
                    response_headers.insert(name.as_str().to_string(), s.to_string());
                }
            }
            let retry_after = response_headers
                .get("retry-after")
                .and_then(|s| parse_retry_after(s));
            let remaining = deadline.saturating_duration_since(Instant::now());
            let body_bytes = read_body_capped(response, policy.max_body_bytes, remaining).await?;
            if is_retryable_status(status, retry_on_5xx) {
                if attempt < MAX_ATTEMPTS {
                    tracing::warn!(
                        attempt = attempt,
                        status = status,
                        "retrying upstream request"
                    );
                    backoff(attempt, retry_after, deadline).await;
                    continue;
                }
                return Err(ProviderError::Upstream { status });
            }
            if status >= 300 {
                // Redirects are disabled, so a 3xx is the endpoint's answer, and
                // every 4xx/5xx past the retry rule is an upstream failure.
                return Err(ProviderError::Upstream { status });
            }
            return Ok(SentResponse {
                status,
                headers: response_headers,
                body: body_bytes,
            });
        }
    }
}

/// Streams the body chunk by chunk, failing with `Response` past the cap
/// instead of buffering the whole body first.
async fn read_body_capped(
    mut response: reqwest::Response,
    max_body_bytes: usize,
    timeout: Duration,
) -> Result<Vec<u8>, ProviderError> {
    let mut body = Vec::new();
    let read = async {
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|err| ProviderError::Network(err.without_url()))?
        {
            if body.len().saturating_add(chunk.len()) > max_body_bytes {
                return Err(ProviderError::Response(
                    "response body exceeded the maximum allowed size".to_string(),
                ));
            }
            body.extend_from_slice(&chunk);
        }
        Ok::<_, ProviderError>(body)
    };
    match tokio::time::timeout(timeout, read).await {
        Err(_) => Err(ProviderError::Timeout),
        Ok(result) => result,
    }
}

fn is_retryable_status(status: u16, retry_on_5xx: bool) -> bool {
    status == 429 || (retry_on_5xx && (500..=599).contains(&status))
}

/// Parses a `Retry-After` value: delay-seconds, or an HTTP-date in the past
/// or future (the delay is clamped at zero). Anything else is ignored, so
/// the caller falls back to exponential backoff.
pub(crate) fn parse_retry_after(raw: &str) -> Option<Duration> {
    let raw = raw.trim();
    if let Ok(secs) = raw.parse::<u64>() {
        return Some(Duration::from_millis(
            secs.saturating_mul(1_000).min(RETRY_AFTER_CAP_MS),
        ));
    }
    // HTTP-date (RFC 9110): compute the delay from now with plain date math.
    http_date_delay(raw).map(|d| d.min(Duration::from_millis(RETRY_AFTER_CAP_MS)))
}

fn http_date_delay(raw: &str) -> Option<Duration> {
    // Parse "Wed, 21 Oct 2015 07:28:00 GMT" without a datetime dependency.
    let (_, rest) = raw.split_once(',')?;
    let rest = rest.trim();
    let mut parts = rest.split_whitespace();
    let day: u32 = parts.next()?.parse().ok()?;
    let month: u32 = month_number(parts.next()?)?;
    let year: u32 = parts.next()?.parse().ok()?;
    let time = parts.next()?;
    let mut time_parts = time.split(':');
    let hour: u32 = time_parts.next()?.parse().ok()?;
    let minute: u32 = time_parts.next()?.parse().ok()?;
    let second: u32 = time_parts.next()?.parse().ok()?;
    let days = days_since_epoch(year, month, day)?;
    let then = u64::try_from(days).ok()?.saturating_mul(86_400)
        + u64::from(hour) * 3_600
        + u64::from(minute) * 60
        + u64::from(second);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(Duration::from_secs(then.saturating_sub(now)))
}

fn month_number(name: &str) -> Option<u32> {
    match name {
        "Jan" => Some(1),
        "Feb" => Some(2),
        "Mar" => Some(3),
        "Apr" => Some(4),
        "May" => Some(5),
        "Jun" => Some(6),
        "Jul" => Some(7),
        "Aug" => Some(8),
        "Sep" => Some(9),
        "Oct" => Some(10),
        "Nov" => Some(11),
        "Dec" => Some(12),
        _ => None,
    }
}

/// Days since 1970-01-01 for a Gregorian date (Howard Hinnant's algorithm).
fn days_since_epoch(year: u32, month: u32, day: u32) -> Option<i64> {
    let (year, month) = if month <= 2 {
        (i64::from(year) - 1, month + 12)
    } else {
        (i64::from(year), month)
    };
    let era = year.div_euclid(400);
    let yoe = (year - era * 400) as u64;
    let mp = (month + 9) % 12;
    let doy = (153 * u64::from(mp) + 2) / 5 + u64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    if day == 0 || day > 31 {
        return None;
    }
    Some(days)
}

async fn backoff(attempt: u32, retry_after: Option<Duration>, deadline: Instant) {
    let delay = match retry_after {
        Some(d) => d,
        None => {
            let idx = (attempt - 1) as usize;
            let base_ms = BACKOFF_MS.get(idx).copied().unwrap_or(4_000);
            Duration::from_millis(jittered(base_ms))
        }
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    let sleep_for = delay.min(remaining);
    if !sleep_for.is_zero() {
        tokio::time::sleep(sleep_for).await;
    }
}

/// Base backoff with ±20% jitter derived from wall-clock nanoseconds, so no
/// extra dependency is needed.
fn jittered(base_ms: u64) -> u64 {
    if base_ms == 0 {
        return 0;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() % 1_000_000_000);
    let quarter = base_ms / 5;
    let shift = (nanos % (quarter.saturating_mul(2).max(1)) as u128) as u64;
    base_ms + shift.saturating_sub(quarter)
}

/// Elapsed latency in milliseconds since `started`, capped at `u32::MAX`.
#[must_use]
pub fn latency_since(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis().min(u128::from(u32::MAX))).unwrap_or(u64::MAX)
}

/// The W3C trace id from a `traceparent` response header
/// (`version-traceid-spanid-flags`), or a raw `x-trace-id` value.
/// Malformed `traceparent` values are ignored.
#[must_use]
pub fn trace_id_from_headers(headers: &BTreeMap<String, String>) -> Option<String> {
    if let Some(tp) = headers.get("traceparent")
        && let Some(id) = parse_traceparent_id(tp)
    {
        return Some(id);
    }
    headers.get("x-trace-id").cloned()
}

fn parse_traceparent_id(value: &str) -> Option<String> {
    let mut parts = value.trim().split('-');
    let _version = parts.next()?;
    let trace_id = parts.next()?;
    let span_id = parts.next()?;
    let flags = parts.next()?;
    if trace_id.len() != 32
        || span_id.len() != 16
        || flags.len() != 2
        || !trace_id.chars().all(|c| c.is_ascii_hexdigit())
        || !span_id.chars().all(|c| c.is_ascii_hexdigit())
        || !flags.chars().all(|c| c.is_ascii_hexdigit())
    {
        return None;
    }
    Some(trace_id.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::{
        EgressPolicy, is_egress_refusal, is_retryable_status, jittered, parse_retry_after,
        trace_id_from_headers,
    };
    use crate::error::ProviderError;
    use std::collections::BTreeMap;
    use std::net::IpAddr;
    use std::str::FromStr;
    use std::time::Duration;

    #[test]
    fn status_retry_rules() {
        assert!(is_retryable_status(429, false));
        assert!(is_retryable_status(500, true));
        assert!(is_retryable_status(503, true));
        assert!(!is_retryable_status(500, false));
        assert!(!is_retryable_status(400, true));
        assert!(!is_retryable_status(200, true));
        assert!(!is_retryable_status(301, true));
    }

    #[test]
    fn jitter_stays_in_band() {
        for _ in 0..200 {
            let j = jittered(1_000);
            assert!((800..=1_200).contains(&j));
        }
        assert_eq!(jittered(0), 0);
    }

    #[test]
    fn retry_after_parsing() {
        assert_eq!(parse_retry_after("1"), Some(Duration::from_millis(1_000)));
        // Saturates instead of overflowing, and caps at 60 s.
        assert_eq!(
            parse_retry_after("18446744073709551615"),
            Some(Duration::from_millis(60_000))
        );
        assert_eq!(
            parse_retry_after("600"),
            Some(Duration::from_millis(60_000))
        );
        // An unparseable value is ignored (falls back to backoff).
        assert_eq!(parse_retry_after("soon"), None);
    }

    /// A synthetic error chain that ends in an `io::Error`, the shape the resolver produces.
    struct Chained(std::io::Error);

    impl std::fmt::Debug for Chained {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("chained error")
        }
    }

    impl std::fmt::Display for Chained {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("chained error")
        }
    }

    impl std::error::Error for Chained {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn an_egress_refusal_is_recognised_by_the_io_kind_not_by_text() {
        let refused = Chained(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "egress blocked by loopback rule",
        ));
        assert!(is_egress_refusal(&refused));
        let refused = Chained(std::io::Error::other("egress blocked by loopback rule"));
        assert!(
            !is_egress_refusal(&refused),
            "the message alone is not a refusal"
        );
        let unconnected = Chained(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "connection refused",
        ));
        assert!(!is_egress_refusal(&unconnected));
    }

    #[test]
    fn egress_blocks_always_and_private_by_flag() {
        let permissive = EgressPolicy::default();
        assert!(permissive.allow_private_networks);
        let strict = EgressPolicy {
            allow_private_networks: false,
            ..EgressPolicy::default()
        };
        // Columns: address, rule when private networks are allowed (the
        // default for self-hosted), rule when they are not. Metadata and
        // link-local stay blocked in both modes.
        let cases: &[(&str, Option<&'static str>, Option<&'static str>)] = &[
            ("169.254.0.1", Some("link-local"), Some("link-local")),
            ("169.254.1.2", Some("link-local"), Some("link-local")),
            ("169.254.169.254", Some("link-local"), Some("link-local")),
            ("169.254.255.255", Some("link-local"), Some("link-local")),
            ("169.255.0.1", None, None),
            (
                "100.100.100.200",
                Some("cloud-metadata"),
                Some("cloud-metadata"),
            ),
            ("fd00:ec2::254", Some("link-local"), Some("link-local")),
            ("fe80::1", Some("link-local"), Some("link-local")),
            (
                "::ffff:169.254.169.254",
                Some("link-local"),
                Some("link-local"),
            ),
            ("::ffff:169.254.0.1", Some("link-local"), Some("link-local")),
            // Loopback is allowed with private networks so local agents work.
            ("127.0.0.1", None, Some("loopback")),
            ("::1", None, Some("loopback")),
            ("10.0.0.5", None, Some("private")),
            ("10.1.2.3", None, Some("private")),
            ("172.16.0.1", None, Some("private")),
            ("172.32.0.1", None, None),
            ("192.168.1.1", None, Some("private")),
            ("100.64.0.1", None, Some("cgnat")),
            ("100.128.0.1", None, None),
            ("fc00::1", None, Some("unique-local")),
            ("fd00::1", None, Some("unique-local")),
            ("0.0.0.0", None, Some("unspecified")),
            ("224.0.0.1", None, Some("multicast")),
            ("8.8.8.8", None, None),
        ];
        for (ip, permissive_rule, strict_rule) in cases {
            let addr = IpAddr::from_str(ip).unwrap();
            assert_eq!(
                permissive.blocked_rule(&addr),
                *permissive_rule,
                "permissive {ip}"
            );
            assert_eq!(strict.blocked_rule(&addr), *strict_rule, "strict {ip}");
        }
    }

    #[test]
    fn check_url_rejects_metadata_address() {
        let error = EgressPolicy::default()
            .check_url("http://169.254.169.254/latest/meta-data/")
            .unwrap_err();
        assert!(matches!(error, ProviderError::Config(_)), "{error:?}");
    }

    #[test]
    fn check_url_rejects_private_addresses_and_names_by_default() {
        let strict = EgressPolicy {
            allow_private_networks: false,
            ..EgressPolicy::default()
        };
        // Metadata and link-local stay blocked with either setting.
        assert!(strict.check_url("http://169.254.169.254/").is_err());
        assert!(
            EgressPolicy::default()
                .check_url("http://169.254.169.254/")
                .is_err()
        );
        for url in [
            "https://127.0.0.1/hook",
            "https://[::1]/hook",
            "https://10.0.0.1/hook",
            "https://172.16.0.1/hook",
            "https://192.168.1.1/hook",
            "https://100.64.0.1/hook",
            "https://[fd00::1]/hook",
            "https://0.0.0.0/hook",
            "https://224.0.0.1/hook",
            "https://localhost/hook",
            "http://api.localhost/hook",
            "https://agent.local/hook",
            "https://agent.internal/hook",
            "https://metadata.google.internal/computeMetadata/v1/",
        ] {
            assert!(strict.check_url(url).is_err(), "{url} was allowed");
        }
        assert_eq!(
            strict
                .check_url("https://localhost/hook")
                .unwrap_err()
                .to_string(),
            "invalid configuration: egress blocked by loopback rule"
        );
        assert_eq!(
            strict
                .check_url("https://agent.local/hook")
                .unwrap_err()
                .to_string(),
            "invalid configuration: egress blocked by private rule"
        );
        // A self-hosted instance may name itself.
        let permissive = EgressPolicy::default();
        assert!(permissive.check_url("http://localhost:8080/hook").is_ok());
        assert!(permissive.check_url("https://agent.local/hook").is_ok());
        assert!(permissive.check_url("https://8.8.8.8/hook").is_ok());
    }

    #[test]
    fn trace_id_parsing() {
        let mut headers = BTreeMap::new();
        headers.insert(
            "traceparent".to_string(),
            "00-0af7651916cd43dd8448eb211c80319c-b9c7c989f97918e1-01".to_string(),
        );
        assert_eq!(
            trace_id_from_headers(&headers).as_deref(),
            Some("0af7651916cd43dd8448eb211c80319c")
        );
        headers.insert("traceparent".to_string(), "not-a-traceparent".to_string());
        assert_eq!(trace_id_from_headers(&headers), None);
        headers.insert("x-trace-id".to_string(), "abc".to_string());
        assert_eq!(trace_id_from_headers(&headers).as_deref(), Some("abc"));
    }
}
