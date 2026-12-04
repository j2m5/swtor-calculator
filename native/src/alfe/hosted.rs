//! Authenticated connections to the two supported hosted services.
use super::{cancelled, provider::MAX_BODY};
use reqwest::{
    header::{HeaderValue, AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER},
    redirect::Policy,
};
use serde_json::Value;
use std::{fs, io::ErrorKind, path::Path, sync::atomic::AtomicBool, time::Duration};

pub(super) const ZAI_BASE: &str = "https://api.z.ai/api/paas/v4";
pub(super) const ZAI_MODEL: &str = "glm-4.5-flash";
pub(super) const ZAI_OVERLOADED: &str = "Z.ai HTTP 429 (1305)";
pub(super) const DEEPSEEK_BASE: &str = "https://api.deepseek.com";
pub(super) const DEEPSEEK_MODEL: &str = "deepseek-flash";
pub(super) const DEEPSEEK_OVERLOADED: &str = "DeepSeek HTTP 503";
const KEY_NEEDED: &str = "missing AI_API_KEY";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Provider {
    Zai,
    DeepSeek,
}

impl Provider {
    pub(super) fn model(self) -> &'static str {
        match self {
            Self::Zai => ZAI_MODEL,
            Self::DeepSeek => DEEPSEEK_MODEL,
        }
    }

    pub(super) fn base(self) -> &'static str {
        match self {
            Self::Zai => ZAI_BASE,
            Self::DeepSeek => DEEPSEEK_BASE,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Zai => "Z.ai",
            Self::DeepSeek => "DeepSeek",
        }
    }

    fn diagnostic(self, message: &str) -> String {
        format!("{} {message}", self.name())
    }
}

enum Reply {
    Complete(Value),
    Retryable(String, Option<Duration>),
}

fn authorization(env_key: Option<String>, env_file: &Path) -> Result<HeaderValue, String> {
    let key = match env_key.filter(|key| !key.trim().is_empty()) {
        Some(key) => key,
        None => {
            let contents = fs::read_to_string(env_file).map_err(|error| {
                if error.kind() == ErrorKind::NotFound {
                    KEY_NEEDED
                } else {
                    "unreadable .env"
                }
            })?;
            let mut found = None;
            for entry in dotenvy::from_read_iter(contents.trim_start_matches('\u{feff}').as_bytes())
            {
                let (name, value) = entry.map_err(|_| "invalid .env")?;
                if name == "AI_API_KEY" {
                    found = Some(value);
                    break;
                }
            }
            found.ok_or(KEY_NEEDED)?
        }
    };
    let key = key.trim();
    if key.is_empty() {
        return Err(KEY_NEEDED.into());
    }
    if !key.bytes().all(|c| c.is_ascii_graphic()) {
        return Err("invalid AI_API_KEY".into());
    }
    let mut header =
        HeaderValue::from_str(&format!("Bearer {key}")).map_err(|_| "invalid AI_API_KEY")?;
    header.set_sensitive(true);
    Ok(header)
}

// Only recognize the two known service formats. Unknown formats remain valid
// so provider-issued key format changes do not become an artificial restriction.
fn validate_service_key(header: &HeaderValue, provider: Provider) -> Result<(), String> {
    let key = header
        .to_str()
        .ok()
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();
    let hex32 = |part: &str| part.len() == 32 && part.bytes().all(|byte| byte.is_ascii_hexdigit());
    let known_zai = key
        .split_once('.')
        .is_some_and(|(id, secret)| hex32(id) && !secret.is_empty());
    let known_deepseek = key.strip_prefix("sk-").is_some_and(hex32);
    if (provider == Provider::DeepSeek && known_zai)
        || (provider == Provider::Zai && known_deepseek)
    {
        return Err(provider.diagnostic("AI_API_KEY belongs to another service"));
    }
    Ok(())
}

pub(super) struct Client {
    http: reqwest::Client,
    runtime: tokio::runtime::Runtime,
    authorization: HeaderValue,
    timeout: Duration,
    provider: Provider,
}

impl Client {
    pub(super) fn connect_for(timeout_ms: u64, provider: Provider) -> Result<Self, String> {
        let env_file = std::env::current_exe()
            .map_err(|_| provider.diagnostic("unreadable .env"))?
            .with_file_name(".env");
        let header = authorization(std::env::var("AI_API_KEY").ok(), &env_file)
            .map_err(|message| provider.diagnostic(&message))?;
        Self::new_for(header, Duration::from_millis(timeout_ms), provider)
    }

    #[cfg(test)]
    fn new(authorization: HeaderValue, timeout: Duration) -> Result<Self, String> {
        Self::new_for(authorization, timeout, Provider::Zai)
    }

    fn new_for(
        mut authorization: HeaderValue,
        timeout: Duration,
        provider: Provider,
    ) -> Result<Self, String> {
        validate_service_key(&authorization, provider)?;
        authorization.set_sensitive(true);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| provider.diagnostic("transport unavailable"))?;
        let http = reqwest::Client::builder()
            .redirect(Policy::none())
            .timeout(timeout)
            .connect_timeout(timeout.min(Duration::from_secs(15)))
            .build()
            .map_err(|_| provider.diagnostic("transport unavailable"))?;
        Ok(Self {
            http,
            runtime,
            authorization,
            timeout,
            provider,
        })
    }

    fn chat_request(&self, payload: &Value) -> Result<reqwest::Request, String> {
        let mut payload = payload.clone();
        let base = self.provider.base();
        if self.provider == Provider::DeepSeek {
            let object = payload.as_object_mut().ok_or("Invalid model request")?;
            object.insert("model".into(), Value::String(self.provider.model().into()));
            object.insert("thinking".into(), serde_json::json!({"type":"disabled"}));
        }
        let body = serde_json::to_vec(&payload).map_err(|_| "Invalid model request")?;
        if body.len() > MAX_BODY {
            return Err("Model request exceeds 2 MiB limit; start a new conversation.".into());
        }
        self.http
            .post(format!("{base}/chat/completions"))
            .header(AUTHORIZATION, self.authorization.clone())
            .header(CONTENT_TYPE, "application/json")
            .body(body)
            .build()
            .map_err(|_| self.provider.diagnostic("transport unavailable"))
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
                        .ok_or_else(|| self.provider.diagnostic("transport unavailable"))?;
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
                    result.unwrap_or_else(|_| Err(self.provider.diagnostic("request timed out")))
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
            return Err(self.provider.diagnostic("response exceeds 2 MiB limit"));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| self.network_error(error))?
        {
            if chunk.len() > MAX_BODY - bytes.len() {
                return Err(self.provider.diagnostic("response exceeds 2 MiB limit"));
            }
            bytes.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            if self.provider == Provider::DeepSeek {
                let message = self
                    .provider
                    .diagnostic(&format!("HTTP {}", status.as_u16()));
                return if matches!(status.as_u16(), 429 | 503) {
                    Ok(Reply::Retryable(message, retry_after))
                } else {
                    Err(message)
                };
            }
            // Provider errors can quote user input. Only expose the numeric codes.
            let parsed = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
            let code = &parsed["error"]["code"];
            let code = code.as_u64().or_else(|| code.as_str()?.parse::<u64>().ok());
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS && code == Some(1305) {
                return Ok(Reply::Retryable(ZAI_OVERLOADED.into(), retry_after));
            }
            let suffix = code.map(|n| format!(" ({n})")).unwrap_or_default();
            return Err(format!("Z.ai HTTP {}{suffix}", status.as_u16()));
        }
        serde_json::from_slice(&bytes)
            .map(Reply::Complete)
            .map_err(|_| self.provider.diagnostic("returned invalid JSON"))
    }

    fn network_error(&self, error: reqwest::Error) -> String {
        self.provider.diagnostic(if error.is_timeout() {
            "request timed out"
        } else {
            "network error"
        })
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

    #[test]
    fn deepseek_request_fixes_model_and_disables_thinking_for_every_payload() {
        let client = Client::new_for(
            HeaderValue::from_static("Bearer synthetic-test"),
            Duration::from_secs(3),
            Provider::DeepSeek,
        )
        .unwrap();
        for payload in [
            json!({"messages":[]}),
            json!({"model":"other","thinking":{"type":"enabled"},"tools":[{"type":"function"}]}),
        ] {
            let request = client.chat_request(&payload).unwrap();
            assert_eq!(
                request.url().as_str(),
                "https://api.deepseek.com/chat/completions"
            );
            let body: Value =
                serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
            assert_eq!(body["model"], "deepseek-flash");
            assert_eq!(body["thinking"], json!({"type":"disabled"}));
            assert!(request.headers()[AUTHORIZATION].is_sensitive());
            assert_eq!(body.get("tools"), payload.get("tools"));
        }
    }

    #[test]
    fn known_credentials_cannot_cross_provider_boundaries() {
        let zai_key = HeaderValue::from_static("Bearer 0123456789abcdef0123456789abcdef.synthetic");
        let deepseek_key = HeaderValue::from_static("Bearer sk-0123456789abcdef0123456789abcdef");
        assert_eq!(
            validate_service_key(&zai_key, Provider::DeepSeek).unwrap_err(),
            "DeepSeek AI_API_KEY belongs to another service"
        );
        assert_eq!(
            validate_service_key(&deepseek_key, Provider::Zai).unwrap_err(),
            "Z.ai AI_API_KEY belongs to another service"
        );
        assert!(validate_service_key(&zai_key, Provider::Zai).is_ok());
        assert!(validate_service_key(&deepseek_key, Provider::DeepSeek).is_ok());
        assert!(validate_service_key(
            &HeaderValue::from_static("Bearer unrecognized-format"),
            Provider::DeepSeek
        )
        .is_ok());
    }

    #[test]
    fn deepseek_statuses_are_redacted_distinct_and_bounded() {
        for (status, attempts, expected) in [
            ("401 Unauthorized", 1, "DeepSeek HTTP 401"),
            ("402 Payment Required", 1, "DeepSeek HTTP 402"),
            ("403 Forbidden", 1, "DeepSeek HTTP 403"),
            ("429 Too Many Requests", 3, "DeepSeek HTTP 429"),
            ("503 Service Unavailable", 3, DEEPSEEK_OVERLOADED),
        ] {
            let (mut client, request, server) = fixture(vec![(
                status,
                "",
                r#"{"error":{"code":"private-credential","message":"private input"}}"#,
            )]);
            client.provider = Provider::DeepSeek;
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
    fn deepseek_grounded_does_not_retry_and_retry_after_respects_budget() {
        for status in ["429 Too Many Requests", "503 Service Unavailable"] {
            let (mut client, request, server) = fixture(vec![(status, "", "private input")]);
            client.provider = Provider::DeepSeek;
            let error = client
                .execute_with_retry(request, &AtomicBool::new(false), false)
                .unwrap_err();
            assert_eq!(error, format!("DeepSeek HTTP {}", &status[..3]));
            assert_eq!(server.join().unwrap().len(), 1);
            let (mut client, request, server) =
                fixture(vec![(status, "Retry-After: 18446744073709551615\r\n", "")]);
            client.provider = Provider::DeepSeek;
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
    fn deepseek_cancellation_interrupts_rate_limit_backoff() {
        let (mut client, request, server) =
            fixture(vec![("429 Too Many Requests", "Retry-After: 1\r\n", "")]);
        client.provider = Provider::DeepSeek;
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
    fn deepseek_recovers_with_identical_payload_and_honors_retry_after() {
        for status in ["429 Too Many Requests", "503 Service Unavailable"] {
            let (mut client, request, server) = fixture(vec![
                (status, "Retry-After: 1\r\n", "private input"),
                ("200 OK", "", r#"{"choices":[]}"#),
            ]);
            client.provider = Provider::DeepSeek;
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
        for provider in [Provider::Zai, Provider::DeepSeek] {
            let destination = TcpListener::bind("127.0.0.1:0").unwrap();
            destination.set_nonblocking(true).unwrap();
            let headers = Box::leak(
                format!(
                    "Location: http://{}/credential-sink\r\n",
                    destination.local_addr().unwrap()
                )
                .into_boxed_str(),
            );
            let (mut client, request, server) =
                fixture(vec![("307 Temporary Redirect", headers, "")]);
            client.provider = provider;
            assert_eq!(
                client
                    .execute(request, &AtomicBool::new(false))
                    .unwrap_err(),
                provider.diagnostic("HTTP 307")
            );
            assert_eq!(server.join().unwrap().len(), 1);
            assert_eq!(
                destination.accept().unwrap_err().kind(),
                ErrorKind::WouldBlock
            );
        }
    }
    use serde_json::json;
    use std::{
        io::{Read, Write},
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
        let client =
            Client::new(HeaderValue::from_static("Bearer synthetic-test"), timeout).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut request = client
            .chat_request(
                &json!({"model":ZAI_MODEL,"messages":[{"role":"user","content":"hello"}]}),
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
        assert_eq!(result.unwrap_err(), "Z.ai HTTP 429 (1305)");
        assert_eq!(requests.len(), 3);
    }

    #[test]
    fn other_rate_limits_are_not_retried() {
        for body in [
            r#"{"error":{"code":"1302"}}"#,
            r#"{"error":{"code":1113}}"#,
            r#"{"error":{"message":"overloaded"}}"#,
        ] {
            let (client, request, server) = fixture(vec![("429 Too Many Requests", "", body)]);
            assert!(client
                .execute(request, &AtomicBool::new(false))
                .unwrap_err()
                .starts_with("Z.ai HTTP 429"));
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
        assert_eq!(result.unwrap_err(), "Z.ai request timed out");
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
            assert_eq!(result.unwrap_err(), ZAI_OVERLOADED);
            assert!(elapsed < Duration::from_secs(1));
        }
    }

    #[test]
    fn grounded_request_is_never_retried_on_overload() {
        let (client, request, server) = fixture(vec![("429 Too Many Requests", "", OVERLOAD_BODY)]);
        let result = client.execute_with_retry(request, &AtomicBool::new(false), false);
        assert_eq!(server.join().unwrap().len(), 1);
        assert_eq!(result.unwrap_err(), ZAI_OVERLOADED);
    }

    #[test]
    fn overload_code_requires_429_and_exact_numeric_code() {
        for (status, body, expected) in [
            ("401 Unauthorized", OVERLOAD_BODY, "Z.ai HTTP 401 (1305)"),
            (
                "403 Forbidden",
                r#"{"error":{"code":1305}}"#,
                "Z.ai HTTP 403 (1305)",
            ),
            (
                "429 Too Many Requests",
                r#"{"error":{"code":"13050"}}"#,
                "Z.ai HTTP 429 (13050)",
            ),
        ] {
            let (client, request, server) = fixture(vec![(status, "", body)]);
            let result = client.execute(request, &AtomicBool::new(false));
            assert_eq!(server.join().unwrap().len(), 1);
            assert_eq!(result.unwrap_err(), expected);
        }
    }

    #[test]
    fn key_precedence_bom_and_errors_never_expose_file_contents() {
        let file = std::env::temp_dir().join(format!("alfe-key-{:016x}.env", fastrand::u64(..)));
        assert_eq!(authorization(None, &file).unwrap_err(), KEY_NEEDED);
        fs::write(
            &file,
            "\u{feff}OTHER=x\r\nexport AI_API_KEY=\"from-file\" # comment\r\n",
        )
        .unwrap();
        let from_file = authorization(None, &file).unwrap();
        assert_eq!(from_file, "Bearer from-file");
        assert!(from_file.is_sensitive());
        fs::write(&file, "bad private-test-credential???\n").unwrap();
        assert_eq!(
            authorization(Some("from-env".into()), &file).unwrap(),
            "Bearer from-env"
        );
        assert_eq!(authorization(None, &file).unwrap_err(), "invalid .env");
        assert_eq!(
            authorization(Some("bad\r\nprivate-test-credential".into()), &file).unwrap_err(),
            "invalid AI_API_KEY"
        );
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn hosted_transport_uses_fixed_https_origin_and_returns_only_error_codes() {
        let fake = HeaderValue::from_static("Bearer synthetic-test");
        let client = Client::new(fake, Duration::from_secs(3)).unwrap();
        let mut req = client.chat_request(&json!({"model":ZAI_MODEL})).unwrap();
        assert_eq!(
            req.url().as_str(),
            "https://api.z.ai/api/paas/v4/chat/completions"
        );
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
                .contains("authorization: bearer synthetic-test"));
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
            "Z.ai HTTP 429 (1305)"
        );
        server.join().unwrap();
    }

    #[test]
    fn stopping_hosted_request_drops_the_inflight_connection() {
        let client = Client::new(
            HeaderValue::from_static("Bearer synthetic-test"),
            Duration::from_secs(6),
        )
        .unwrap();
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
