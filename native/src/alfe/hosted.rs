//! Device-authenticated turns sent only to the project gateway.
use super::{cancelled, provider::MAX_BODY, ProviderConfig};
use reqwest::{
    header::{HeaderValue, CONTENT_TYPE, RETRY_AFTER},
    redirect::Policy,
};
use serde_json::Value;
use std::{sync::atomic::AtomicBool, time::Duration};

pub(super) const OVERLOADED_429: &str = "AI service HTTP 429 (1305)";
pub(super) const OVERLOADED_503: &str = "AI service HTTP 503";

#[derive(serde::Deserialize)]
pub(crate) struct Quota {
    pub limit: u32,
    pub remaining: u32,
    pub resets_in: u32,
}

impl Quota {
    fn parse(value: Value) -> Result<Self, String> {
        let invalid = "AI service returned invalid quota";
        let q: Self = serde_json::from_value(value).map_err(|_| invalid)?;
        if q.limit == 0
            || q.remaining > q.limit
            || q.resets_in > 3 * 3600
            || (q.resets_in == 0 && q.remaining != q.limit)
        {
            return Err(invalid.into());
        }
        Ok(q)
    }
}

pub(crate) fn fetch_quota() -> Result<Option<Quota>, String> {
    let mut config = ProviderConfig::from_env()?;
    if !config.is_hosted() {
        return Ok(None);
    }
    config.timeout_ms = config.timeout_ms.min(5000);
    let client = Client::connect(&config)?;
    let reply =
        client.execute_with_retry(client.quota_request()?, &AtomicBool::new(false), false)?;
    Quota::parse(reply).map(Some)
}

enum Reply {
    Complete(Value),
    Retryable(String, Option<Duration>),
}

pub(super) struct Client {
    http: reqwest::Client,
    runtime: tokio::runtime::Runtime,
    device: HeaderValue,
    timeout: Duration,
    base_url: String,
}

impl Client {
    pub(super) fn connect(config: &ProviderConfig) -> Result<Self, String> {
        Self::with_device(config, &super::device::token()?)
    }

    fn with_device(config: &ProviderConfig, proof: &str) -> Result<Self, String> {
        if !config.is_hosted() {
            return Err("AI service invalid gateway endpoint".into());
        }
        let mut device =
            HeaderValue::from_str(proof).map_err(|_| "AI service device identity unavailable")?;
        device.set_sensitive(true);
        let ca = reqwest::Certificate::from_pem(include_bytes!("../../assets/alfe-gateway-ca.pem"))
            .map_err(|_| "AI service trust configuration unavailable")?;
        let timeout = Duration::from_millis(config.timeout_ms);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "AI service transport unavailable")?;
        let http = reqwest::Client::builder()
            .redirect(Policy::none())
            .no_proxy()
            .tls_built_in_root_certs(false)
            .add_root_certificate(ca)
            .timeout(timeout)
            .connect_timeout(timeout.min(Duration::from_secs(15)))
            .build()
            .map_err(|_| "AI service transport unavailable")?;
        Ok(Self {
            http,
            runtime,
            device,
            timeout,
            base_url: config.base_url.clone(),
        })
    }

    fn chat_request(&self, payload: &Value) -> Result<reqwest::Request, String> {
        let mut payload = payload.clone();
        let object = payload.as_object_mut().ok_or("Invalid model request")?;
        object.remove("model");
        let body = serde_json::to_vec(&payload).map_err(|_| "Invalid model request")?;
        if body.len() > MAX_BODY {
            return Err("Model request exceeds 2 MiB limit; start a new conversation.".into());
        }
        self.http
            .post(format!("{}/turn", self.base_url))
            .header("X-Alfe-Device", self.device.clone())
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .build()
            .map_err(|_| "AI service transport unavailable".to_owned())
    }

    fn quota_request(&self) -> Result<reqwest::Request, String> {
        self.http
            .get(format!("{}/quota", self.base_url))
            .header("X-Alfe-Device", self.device.clone())
            .build()
            .map_err(|_| "AI service transport unavailable".to_owned())
    }

    pub(super) fn complete(&self, payload: &Value, cancel: &AtomicBool) -> Result<Value, String> {
        cancelled(cancel)?;
        self.execute(self.chat_request(payload)?, cancel)
    }

    // Grounded commands must not repeat a request that could produce a mutation.
    pub(super) fn complete_once(
        &self,
        payload: &Value,
        cancel: &AtomicBool,
    ) -> Result<Value, String> {
        cancelled(cancel)?;
        self.execute_with_retry(self.chat_request(payload)?, cancel, false)
    }

    fn execute(&self, request: reqwest::Request, cancel: &AtomicBool) -> Result<Value, String> {
        self.execute_with_retry(request, cancel, true)
    }

    fn execute_with_retry(
        &self,
        request: reqwest::Request,
        cancel: &AtomicBool,
        retry: bool,
    ) -> Result<Value, String> {
        self.runtime.block_on(async {
            let stopping = async {
                while cancelled(cancel).is_ok() {
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
            };
            let exchange = async {
                let started = tokio::time::Instant::now();
                for attempt in 0..3 {
                    cancelled(cancel)?;
                    // Serialized JSON bodies are clonable. Keep every attempt on the
                    // identical origin with the identical payload and sensitive header.
                    let next = request
                        .try_clone()
                        .ok_or_else(|| "AI service transport unavailable")?;
                    match self.exchange(next).await? {
                        Reply::Complete(value) => return Ok(value),
                        Reply::Retryable(message, _) if !retry || attempt == 2 => {
                            return Err(message)
                        }
                        Reply::Retryable(message, retry_after) => {
                            let remaining = self.timeout.saturating_sub(started.elapsed());
                            // A server wait beyond this call's budget cannot recover
                            // here. Preserve the confirmed overload for the caller.
                            if retry_after.is_some_and(|wait| wait >= remaining) {
                                return Err(message);
                            }
                            let backoff = Duration::from_millis(
                                500 * (1 << attempt) + fastrand::u64(0..=200),
                            );
                            // Never create a timer beyond the overall deadline, even
                            // for an arbitrarily large server Retry-After value.
                            let wait = retry_after.unwrap_or_default().max(backoff);
                            tokio::time::sleep(wait.min(self.timeout)).await;
                        }
                    }
                }
                unreachable!()
            };
            tokio::select! {
                biased;
                _ = stopping => Err("Alfe request cancelled".into()),
                result = tokio::time::timeout(self.timeout, exchange) => {
                    result.unwrap_or_else(|_| Err("AI service request timed out".into()))
                },
            }
        })
    }

    async fn exchange(&self, request: reqwest::Request) -> Result<Reply, String> {
        let mut response = self
            .http
            .execute(request)
            .await
            .map_err(|error| self.network_error(error))?;
        let status = response.status();
        let retry_after = response.headers().get(RETRY_AFTER).and_then(retry_after);
        if response
            .content_length()
            .is_some_and(|n| n > MAX_BODY as u64)
        {
            return Err("AI service response exceeds 2 MiB limit".into());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| self.network_error(error))?
        {
            if chunk.len() > MAX_BODY - bytes.len() {
                return Err("AI service response exceeds 2 MiB limit".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            // Provider errors can quote user input. Only expose the numeric codes.
            let parsed = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
            if status == reqwest::StatusCode::FORBIDDEN
                && parsed["error"]["code"] == "device_pending"
            {
                if let Some(code) = parsed["error"]["device_code"].as_str().filter(|code| {
                    code.len() == 24
                        && code
                            .bytes()
                            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                }) {
                    return Err(format!("AI service device_pending {code}"));
                }
            }
            let code = &parsed["error"]["code"];
            let code = code.as_u64().or_else(|| code.as_str()?.parse::<u64>().ok());
            if status == reqwest::StatusCode::SERVICE_UNAVAILABLE {
                return Ok(Reply::Retryable(OVERLOADED_503.into(), retry_after));
            }
            let suffix = code.map(|n| format!(" ({n})")).unwrap_or_default();
            let message = format!("AI service HTTP {}{suffix}", status.as_u16());
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS && matches!(code, None | Some(1305))
            {
                return Ok(Reply::Retryable(message, retry_after));
            }
            return Err(message);
        }
        serde_json::from_slice(&bytes)
            .map(Reply::Complete)
            .map_err(|_| "AI service returned invalid JSON".into())
    }

    fn network_error(&self, error: reqwest::Error) -> String {
        if error.is_timeout() {
            "AI service request timed out".into()
        } else {
            "AI service network error".into()
        }
    }
}

fn retry_after(value: &HeaderValue) -> Option<Duration> {
    let text = value.to_str().ok()?.trim();
    if let Ok(seconds) = text.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let date = chrono::DateTime::parse_from_rfc2822(text).ok()?;
    let deadline: std::time::SystemTime = date.with_timezone(&chrono::Utc).into();
    Some(
        deadline
            .duration_since(std::time::SystemTime::now())
            .unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(timeout: Duration) -> Client {
        let config = ProviderConfig::from_settings(None, None, timeout.as_millis() as u64).unwrap();
        Client::with_device(&config, "fixture-opaque-device-proof").unwrap()
    }

    #[test]
    fn gateway_request_has_device_proof_but_no_provider_credentials_or_model() {
        let client = client(Duration::from_secs(3));
        let payload =
            json!({"model":"private-provider-model", "messages":[], "tools":[{"type":"function"}]});
        let request = client.chat_request(&payload).unwrap();
        let body: Value =
            serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(request.url().as_str(), "https://78.17.221.62:18443/v1/turn");
        assert!(request.headers().get("authorization").is_none());
        let proof = &request.headers()["x-alfe-device"];
        assert!(proof.is_sensitive());
        assert!(!proof.is_empty());
        assert!(body.get("model").is_none());
        assert_eq!(body["messages"], payload["messages"]);
        assert_eq!(body["tools"], payload["tools"]);
    }

    #[test]
    fn quota_reads_use_device_authentication_without_a_chat_payload() {
        let client = client(Duration::from_secs(3));
        let request = client.quota_request().unwrap();
        assert_eq!(request.method(), reqwest::Method::GET);
        assert_eq!(
            request.url().as_str(),
            "https://78.17.221.62:18443/v1/quota"
        );
        assert!(request.headers()["x-alfe-device"].is_sensitive());
        assert!(request.body().is_none());
        for value in [
            json!({"limit":0,"remaining":0,"resets_in":0}),
            json!({"limit":100,"remaining":101,"resets_in":1}),
            json!({"limit":100,"remaining":50,"resets_in":0}),
            json!({"limit":100,"remaining":50,"resets_in":999999999}),
        ] {
            assert!(Quota::parse(value).is_err());
        }
    }

    #[test]
    fn only_a_valid_gateway_pending_code_is_exposed() {
        for (body, expected) in [
            (
                r#"{"error":{"code":"device_pending","device_code":"0123456789abcdef01234567","message":"private secret"}}"#,
                "AI service device_pending 0123456789abcdef01234567",
            ),
            (
                r#"{"error":{"code":"device_pending","device_code":"SECRET"}}"#,
                "AI service HTTP 403",
            ),
            (
                r#"{"error":{"code":"forbidden","message":"private secret"}}"#,
                "AI service HTTP 403",
            ),
        ] {
            let (client, request, server) = fixture(vec![("403 Forbidden", "", body)]);
            assert_eq!(
                client
                    .execute(request, &AtomicBool::new(false))
                    .unwrap_err(),
                expected
            );
            assert_eq!(server.join().unwrap().len(), 1);
        }
    }
    #[test]
    fn service_statuses_are_redacted_distinct_and_bounded() {
        for (status, attempts, expected) in [
            ("401 Unauthorized", 1, "AI service HTTP 401"),
            ("402 Payment Required", 1, "AI service HTTP 402"),
            ("403 Forbidden", 1, "AI service HTTP 403"),
            ("429 Too Many Requests", 3, "AI service HTTP 429"),
            ("503 Service Unavailable", 3, OVERLOADED_503),
        ] {
            let (client, request, server) = fixture(vec![(
                status,
                "",
                r#"{"error":{"code":"private-credential","message":"private input"}}"#,
            )]);

            assert_eq!(
                client
                    .execute(request, &AtomicBool::new(false))
                    .unwrap_err(),
                expected
            );
            assert_eq!(server.join().unwrap().len(), attempts);
        }
    }

    #[test]
    fn hosted_grounded_does_not_retry_and_retry_after_respects_budget() {
        for status in ["429 Too Many Requests", "503 Service Unavailable"] {
            let (client, request, server) = fixture(vec![(status, "", "private input")]);

            let error = client
                .execute_with_retry(request, &AtomicBool::new(false), false)
                .unwrap_err();
            assert_eq!(error, format!("AI service HTTP {}", &status[..3]));
            assert_eq!(server.join().unwrap().len(), 1);
            let (client, request, server) =
                fixture(vec![(status, "Retry-After: 18446744073709551615\r\n", "")]);

            assert_eq!(
                client
                    .execute(request, &AtomicBool::new(false))
                    .unwrap_err(),
                error
            );
            assert_eq!(server.join().unwrap().len(), 1);
        }
    }

    #[test]
    fn hosted_cancellation_interrupts_rate_limit_backoff() {
        let (client, request, server) =
            fixture(vec![("429 Too Many Requests", "Retry-After: 1\r\n", "")]);

        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let error = thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(150));
                cancel.store(true, Ordering::Release);
            });
            client.execute(request, &cancel).unwrap_err()
        });
        assert_eq!(error, "Alfe request cancelled");
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(server.join().unwrap().len(), 1);
    }

    #[test]
    fn hosted_recovers_with_identical_payload_and_honors_retry_after() {
        for status in ["429 Too Many Requests", "503 Service Unavailable"] {
            let (client, request, server) = fixture(vec![
                (status, "Retry-After: 1\r\n", "private input"),
                ("200 OK", "", r#"{"choices":[]}"#),
            ]);

            let started = Instant::now();
            assert_eq!(
                client.execute(request, &AtomicBool::new(false)).unwrap(),
                json!({"choices":[]})
            );
            assert!(started.elapsed() >= Duration::from_secs(1));
            let requests = server.join().unwrap();
            assert_eq!(requests.len(), 2);
            assert_eq!(requests[0], requests[1]);
        }
    }

    #[test]
    fn hosted_redirects_are_never_followed() {
        let destination = TcpListener::bind("127.0.0.1:0").unwrap();
        destination.set_nonblocking(true).unwrap();
        let headers = Box::leak(
            format!(
                "Location: http://{}/credential-sink\r\n",
                destination.local_addr().unwrap()
            )
            .into_boxed_str(),
        );
        let (client, request, server) = fixture(vec![("307 Temporary Redirect", headers, "")]);
        assert_eq!(
            client
                .execute(request, &AtomicBool::new(false))
                .unwrap_err(),
            "AI service HTTP 307"
        );
        assert_eq!(server.join().unwrap().len(), 1);
        assert_eq!(
            destination.accept().unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
    }
    use serde_json::json;
    use std::{
        io::{ErrorKind, Read, Write},
        net::TcpListener,
        sync::atomic::Ordering,
        thread,
        time::Instant,
    };

    fn fixture(
        responses: Vec<(&'static str, &'static str, &'static str)>,
    ) -> (Client, reqwest::Request, thread::JoinHandle<Vec<Vec<u8>>>) {
        fixture_with_timeout(responses, Duration::from_secs(8))
    }

    fn fixture_with_timeout(
        responses: Vec<(&'static str, &'static str, &'static str)>,
        timeout: Duration,
    ) -> (Client, reqwest::Request, thread::JoinHandle<Vec<Vec<u8>>>) {
        let client = client(timeout);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut request = client
            .chat_request(
                &json!({"model":"fixture","messages":[{"role":"user","content":"hello"}]}),
            )
            .unwrap();
        *request.url_mut() = format!("http://{}/chat", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            let mut idle = Instant::now();
            while idle.elapsed() < Duration::from_secs(3) {
                let (mut socket, _) = match listener.accept() {
                    Ok(peer) => peer,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut bytes = Vec::new();
                let mut buf = [0; 4096];
                loop {
                    let n = socket.read(&mut buf).unwrap();
                    assert!(n > 0);
                    bytes.extend_from_slice(&buf[..n]);
                    if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase();
                        let length: usize = headers
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length: "))
                            .unwrap()
                            .parse()
                            .unwrap();
                        if bytes.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                let index = requests.len();
                requests.push(bytes);
                let (status, headers, body) = responses[index.min(responses.len() - 1)];
                write!(socket, "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}", body.len()).unwrap();
                idle = Instant::now();
            }
            requests
        });
        (client, request, server)
    }

    const OVERLOAD_BODY: &str = r#"{"error":{"code":"1305","message":"private test input"}}"#;

    #[test]
    fn overload_recovers_with_identical_request_and_retry_after() {
        let (client, request, server) = fixture(vec![
            ("429 Too Many Requests", "Retry-After: 1\r\n", OVERLOAD_BODY),
            ("200 OK", "", r#"{"choices":[]}"#),
        ]);
        let start = Instant::now();
        let result = client.execute(request, &AtomicBool::new(false));
        let elapsed = start.elapsed();
        let requests = server.join().unwrap();
        assert_eq!(result.unwrap(), json!({"choices":[]}));
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0], requests[1]);
        assert!(elapsed >= Duration::from_secs(1));
    }

    #[test]
    fn persistent_overload_is_bounded_and_redacted() {
        let (client, request, server) = fixture(vec![("429 Too Many Requests", "", OVERLOAD_BODY)]);
        let result = client.execute(request, &AtomicBool::new(false));
        let requests = server.join().unwrap();
        assert_eq!(result.unwrap_err(), "AI service HTTP 429 (1305)");
        assert_eq!(requests.len(), 3);
    }

    #[test]
    fn application_specific_rate_limits_are_not_retried() {
        for body in [r#"{"error":{"code":"1302"}}"#, r#"{"error":{"code":1113}}"#] {
            let (client, request, server) = fixture(vec![("429 Too Many Requests", "", body)]);
            assert!(client
                .execute(request, &AtomicBool::new(false))
                .unwrap_err()
                .starts_with("AI service HTTP 429"));
            assert_eq!(server.join().unwrap().len(), 1);
        }
    }

    #[test]
    fn cancellation_interrupts_overload_backoff() {
        let (client, request, server) = fixture(vec![(
            "429 Too Many Requests",
            "Retry-After: 1\r\n",
            OVERLOAD_BODY,
        )]);
        let cancel = AtomicBool::new(false);
        let start = Instant::now();
        let result = thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(150));
                cancel.store(true, Ordering::Release);
            });
            client.execute(request, &cancel)
        });
        let elapsed = start.elapsed();
        assert_eq!(server.join().unwrap().len(), 1);
        assert_eq!(result.unwrap_err(), "Alfe request cancelled");
        assert!(elapsed < Duration::from_secs(1));
    }

    #[test]
    fn configured_timeout_includes_overload_backoff() {
        let (client, request, server) = fixture_with_timeout(
            vec![("429 Too Many Requests", "", OVERLOAD_BODY)],
            Duration::from_secs(1),
        );
        // The configured deadline must cover every attempt and every wait.
        let start = Instant::now();
        let result = client.execute(request, &AtomicBool::new(false));
        let elapsed = start.elapsed();
        assert_eq!(server.join().unwrap().len(), 2);
        assert_eq!(result.unwrap_err(), "AI service request timed out");
        assert!(elapsed >= Duration::from_millis(800) && elapsed < Duration::from_secs(2));
    }

    #[test]
    fn retry_after_beyond_deadline_preserves_known_overload() {
        for header in [
            "Retry-After: 30\r\n",
            "Retry-After: Thu, 01 Jan 2099 00:00:00 GMT\r\n",
            "Retry-After: 18446744073709551615\r\n",
        ] {
            let (client, request, server) = fixture_with_timeout(
                vec![("429 Too Many Requests", header, OVERLOAD_BODY)],
                Duration::from_secs(2),
            );
            let start = Instant::now();
            let result = client.execute(request, &AtomicBool::new(false));
            let elapsed = start.elapsed();
            assert_eq!(server.join().unwrap().len(), 1);
            assert_eq!(result.unwrap_err(), OVERLOADED_429);
            assert!(elapsed < Duration::from_secs(1));
        }
    }

    #[test]
    fn grounded_request_is_never_retried_on_overload() {
        let (client, request, server) = fixture(vec![("429 Too Many Requests", "", OVERLOAD_BODY)]);
        let result = client.execute_with_retry(request, &AtomicBool::new(false), false);
        assert_eq!(server.join().unwrap().len(), 1);
        assert_eq!(result.unwrap_err(), OVERLOADED_429);
    }

    #[test]
    fn overload_code_requires_429_and_exact_numeric_code() {
        for (status, body, expected) in [
            (
                "401 Unauthorized",
                OVERLOAD_BODY,
                "AI service HTTP 401 (1305)",
            ),
            (
                "403 Forbidden",
                r#"{"error":{"code":1305}}"#,
                "AI service HTTP 403 (1305)",
            ),
            (
                "429 Too Many Requests",
                r#"{"error":{"code":"13050"}}"#,
                "AI service HTTP 429 (13050)",
            ),
        ] {
            let (client, request, server) = fixture(vec![(status, "", body)]);
            let result = client.execute(request, &AtomicBool::new(false));
            assert_eq!(server.join().unwrap().len(), 1);
            assert_eq!(result.unwrap_err(), expected);
        }
    }

    #[test]
    fn hosted_transport_uses_configured_https_origin_and_returns_only_error_codes() {
        let client = client(Duration::from_secs(3));
        let mut req = client.chat_request(&json!({"model":"fixture"})).unwrap();
        assert_eq!(req.url().as_str(), "https://78.17.221.62:18443/v1/turn");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        *req.url_mut() = format!("http://{}/chat", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut input = [0; 4096];
            let mut headers = Vec::new();
            while !headers.windows(4).any(|s| s == b"\r\n\r\n") {
                let n = socket.read(&mut input).unwrap();
                assert!(n > 0);
                headers.extend_from_slice(&input[..n]);
            }
            assert!(String::from_utf8_lossy(&headers)
                .to_ascii_lowercase()
                .contains("x-alfe-device: "));
            let body = r#"{"error":{"code":"1305","message":"private test input"}}"#;
            write!(
                socket,
                "HTTP/1.1 429 Too Many Requests\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });
        assert_eq!(
            client
                .execute_with_retry(req, &AtomicBool::new(false), false)
                .unwrap_err(),
            "AI service HTTP 429 (1305)"
        );
        server.join().unwrap();
    }

    #[test]
    fn stopping_hosted_request_drops_the_inflight_connection() {
        let client = client(Duration::from_secs(6));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut req = client.chat_request(&json!({})).unwrap();
        *req.url_mut() = format!("http://{}", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let cancel = AtomicBool::new(false);
        let start = Instant::now();
        thread::scope(|s| {
            s.spawn(|| {
                let (mut peer, _) = listener.accept().unwrap();
                peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut buf = [0; 2048];
                assert!(peer.read(&mut buf).unwrap() > 0);
                cancel.store(true, Ordering::Release);
                loop {
                    match peer.read(&mut buf) {
                        Ok(0) => break,
                        Ok(_) => continue,
                        Err(error)
                            if matches!(
                                error.kind(),
                                ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
                            ) =>
                        {
                            break
                        }
                        Err(error) => panic!("in-flight request did not close: {error}"),
                    }
                }
            });
            let error = client.execute(req, &cancel).unwrap_err();
            assert!(error.contains("cancel"));
            drop(client);
        });
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
