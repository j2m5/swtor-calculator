use serde_json::Value;
use std::{
    io::{Read, Write},
    net::{IpAddr, SocketAddr, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(super) const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_HEADERS: usize = 32 * 1024;

pub fn validate_base(base: &str) -> Result<(), String> {
    endpoint(base).map(|_| ())
}

fn endpoint(base: &str) -> Result<(SocketAddr, String, String), String> {
    let tail = base
        .strip_prefix("http://")
        .ok_or("Alfe supports local HTTP endpoints only (http://127.0.0.1:11434/v1).")?;
    if tail.chars().any(|c| c.is_whitespace() || c.is_control()) || tail.contains(['@', '?', '#']) {
        return Err("Invalid local model URL".into());
    }
    let (authority, path) = tail.split_once('/').unwrap_or((tail, ""));
    let addr: SocketAddr = if let Some(port) = authority.strip_prefix("localhost:") {
        SocketAddr::new(
            IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            port.parse().map_err(|_| "Invalid port")?,
        )
    } else if authority == "localhost" {
        "127.0.0.1:80".parse().unwrap()
    } else {
        authority
            .parse()
            .or_else(|_| {
                authority
                    .parse::<IpAddr>()
                    .map(|ip| SocketAddr::new(ip, 80))
            })
            .map_err(|_| "Use a loopback IP address or localhost with a port")?
    };
    if !addr.ip().is_loopback() {
        return Err(
            "Only local model endpoints are allowed; remote network access is disabled.".into(),
        );
    }
    let path = if path.is_empty() {
        String::new()
    } else {
        format!("/{}", path.trim_end_matches('/'))
    };
    Ok((addr, authority.to_owned(), path))
}

fn check(cancel: &AtomicBool, deadline: Instant) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Alfe request cancelled".into());
    }
    if Instant::now() >= deadline {
        return Err("Local model request timed out; retry when the model is ready.".into());
    }
    Ok(())
}

fn retryable(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::Interrupted
    )
}

/// A bounded HTTP/1.1 client for numeric loopback endpoints; no DNS, proxies,
/// redirects, credentials or external network access. Both common body framings
/// are supported, including chunk extensions and trailers.
pub fn request(
    base: &str,
    path: &str,
    body: Option<&Value>,
    cancel: &AtomicBool,
    timeout_ms: u64,
) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(1, 600_000));
    check(cancel, deadline)?;
    let (addr, host, prefix) = endpoint(base)?;
    if !path.starts_with('/') || path.bytes().any(|b| b <= 32 || b >= 127) {
        return Err("Invalid endpoint path".into());
    }
    let mut socket = TcpStream::connect_timeout(&addr,Duration::from_millis(timeout_ms.clamp(1,1000)))
        .map_err(|_| "Cannot reach the local model server. Start a local tool-capable Ollama or llama.cpp server and set ALFE_BASE_URL / ALFE_MODEL.".to_owned())?;
    socket
        .set_read_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    socket
        .set_write_timeout(Some(Duration::from_millis(200)))
        .map_err(|e| e.to_string())?;
    let payload = body.map(Value::to_string).unwrap_or_default();
    if payload.len() > MAX_BODY {
        return Err("Model request exceeds 2 MiB limit; start a new conversation.".into());
    }
    let method = if body.is_some() { "POST" } else { "GET" };
    let request = format!("{method} {prefix}{path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nAccept: application/json\r\nAccept-Encoding: identity\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{payload}",payload.len());
    let mut sent = 0;
    while sent < request.len() {
        check(cancel, deadline)?;
        match socket.write(&request.as_bytes()[sent..]) {
            Ok(0) => return Err("Local server closed while receiving request".into()),
            Ok(n) => sent += n,
            Err(e) if retryable(&e) => {}
            Err(_) => return Err("Failed to send request to local model".into()),
        }
    }
    let mut received = Vec::new();
    let mut framing = None;
    loop {
        check(cancel, deadline)?;
        if framing.is_none() {
            if let Some(end) = received.windows(4).position(|w| w == b"\r\n\r\n") {
                if end > MAX_HEADERS {
                    return Err("Local HTTP headers exceed limit".into());
                }
                framing = Some((end + 4, parse_headers(&received[..end])?));
            } else if received.len() > MAX_HEADERS {
                return Err("Local HTTP headers exceed limit".into());
            }
        }
        if let Some((start, ref frame)) = framing {
            if let Some(body) = complete_body(&received[start..], frame, false)? {
                return serde_json::from_slice(&body)
                    .map_err(|_| "Local model returned invalid JSON".into());
            }
        }
        if received.len() > MAX_BODY + MAX_HEADERS {
            return Err("Local model response exceeds 2 MiB limit".into());
        }
        let mut bytes = [0; 8192];
        match socket.read(&mut bytes) {
            Ok(0) => {
                let (start, frame) = framing.ok_or("Incomplete local HTTP response")?;
                let body = complete_body(&received[start..], &frame, true)?
                    .ok_or("Truncated local model response")?;
                return serde_json::from_slice(&body)
                    .map_err(|_| "Local model returned invalid JSON".into());
            }
            Ok(n) => received.extend_from_slice(&bytes[..n]),
            Err(e) if retryable(&e) => {}
            Err(_) => return Err("Failed to read local model response".into()),
        }
    }
}

enum Framing {
    Length(usize),
    Chunked,
    Close,
}

fn parse_headers(bytes: &[u8]) -> Result<Framing, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Invalid HTTP headers")?;
    let mut lines = text.split("\r\n");
    let mut status = lines.next().unwrap_or_default().split_whitespace();
    if !matches!(status.next(), Some("HTTP/1.1" | "HTTP/1.0")) {
        return Err("Invalid local HTTP status".into());
    }
    let code: u16 = status
        .next()
        .unwrap_or_default()
        .parse()
        .map_err(|_| "Invalid local HTTP status")?;
    if !(200..300).contains(&code) {
        return Err(format!("Local model server returned HTTP {code}. Check the model name and tool-calling support, then retry."));
    }
    let mut length = None;
    let mut chunked = false;
    for line in lines {
        let (key, value) = line.split_once(':').ok_or("Malformed HTTP header")?;
        match key.to_ascii_lowercase().as_str() {
            "content-length" => {
                let n: usize = value.trim().parse().map_err(|_| "Invalid content length")?;
                if n > MAX_BODY || length.is_some() {
                    return Err("Invalid or oversized content length".into());
                }
                length = Some(n);
            }
            "transfer-encoding" => {
                if !value.trim().eq_ignore_ascii_case("chunked") || chunked {
                    return Err("Unsupported HTTP transfer encoding".into());
                }
                chunked = true;
            }
            "content-encoding" if !value.trim().eq_ignore_ascii_case("identity") => {
                return Err("Unsupported HTTP content encoding".into())
            }
            _ => {}
        }
    }
    if chunked && length.is_some() {
        return Err("Ambiguous HTTP response framing".into());
    }
    Ok(if chunked {
        Framing::Chunked
    } else if let Some(n) = length {
        Framing::Length(n)
    } else {
        Framing::Close
    })
}

fn complete_body(bytes: &[u8], frame: &Framing, eof: bool) -> Result<Option<Vec<u8>>, String> {
    match frame {
        Framing::Length(n) => Ok((bytes.len() >= *n).then(|| bytes[..*n].to_vec())),
        Framing::Close => Ok(eof.then(|| bytes.to_vec())),
        Framing::Chunked => {
            let mut cursor = 0;
            let mut body = Vec::new();
            loop {
                let Some(end) = bytes[cursor..].windows(2).position(|w| w == b"\r\n") else {
                    return Ok(None);
                };
                if end > 1024 {
                    return Err("Oversized HTTP chunk header".into());
                }
                let line = std::str::from_utf8(&bytes[cursor..cursor + end])
                    .map_err(|_| "Invalid HTTP chunk")?;
                let len = usize::from_str_radix(line.split(';').next().unwrap_or_default(), 16)
                    .map_err(|_| "Invalid HTTP chunk size")?;
                cursor += end + 2;
                if len == 0 {
                    if bytes[cursor..].starts_with(b"\r\n")
                        || bytes[cursor..].windows(4).any(|w| w == b"\r\n\r\n")
                    {
                        return Ok(Some(body));
                    }
                    return Ok(None);
                }
                if len > MAX_BODY - body.len() {
                    return Err("Local HTTP body exceeds limit".into());
                }
                if bytes.len() - cursor < len + 2 {
                    return Ok(None);
                }
                body.extend_from_slice(&bytes[cursor..cursor + len]);
                cursor += len;
                if &bytes[cursor..cursor + 2] != b"\r\n" {
                    return Err("Invalid HTTP chunk terminator".into());
                }
                cursor += 2;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    #[test]
    fn content_length_and_chunked_json() {
        for chunked in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}/v1", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                let mut bytes = [0; 8192];
                socket.read(&mut bytes).unwrap();
                let body = r#"{"ok":true}"#;
                let reply = if chunked {
                    format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x};extension=yes\r\n{body}\r\n0\r\nX-Test: ok\r\n\r\n",body.len())
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                };
                socket.write_all(reply.as_bytes()).unwrap();
            });
            assert_eq!(
                request(&base, "/models", None, &AtomicBool::new(false), 2000).unwrap()["ok"],
                true
            );
        }
    }

    #[test]
    fn invalid_framing_redirects_and_oversized_bodies_fail_closed() {
        for header in [
            "HTTP/1.1 302 Found\r\nLocation: https://example.org",
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nTransfer-Encoding: chunked",
            "HTTP/1.1 200 OK\r\nContent-Length: 999999999",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: gzip",
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nContent-Length: 3",
        ] {
            assert!(parse_headers(header.as_bytes()).is_err(), "{header}");
        }
        assert!(complete_body(b"3\r\nabcXX", &Framing::Chunked, false).is_err());
        assert!(complete_body(b"ffffffff\r\n", &Framing::Chunked, false).is_err());
        assert!(complete_body(b"2\r\nx", &Framing::Chunked, true)
            .unwrap()
            .is_none());
        for base in [
            "https://127.0.0.1/v1",
            "http://example.org/v1",
            "http://192.168.1.1/v1",
            "http://127.0.0.1@evil/v1",
            "http://127.0.0.1:12/\r\nInjected: yes",
        ] {
            assert!(validate_base(base).is_err(), "{base}");
        }
        assert!(validate_base("http://[::1]:8080/v1").is_ok());
        assert!(validate_base("http://localhost:11434/v1").is_ok());
    }

    #[test]
    fn cancellation_and_deadline_interrupt_a_stalled_local_server() {
        for cancel_request in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}/v1", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                let mut bytes = [0; 8192];
                socket.read(&mut bytes).unwrap();
                std::thread::sleep(Duration::from_millis(450));
            });
            let cancel = std::sync::Arc::new(AtomicBool::new(false));
            let signal = cancel.clone();
            let toggle = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                if cancel_request {
                    signal.store(true, Ordering::Relaxed);
                }
            });
            let now = Instant::now();
            let result = request(
                &base,
                "/models",
                None,
                &cancel,
                if cancel_request { 2000 } else { 100 },
            )
            .unwrap_err();
            assert!(
                result.contains(if cancel_request {
                    "cancel"
                } else {
                    "timed out"
                }),
                "{result}"
            );
            assert!(now.elapsed() < Duration::from_secs(1));
            toggle.join().unwrap();
            server.join().unwrap();
        }
    }

    #[test]
    fn truncated_content_length_is_not_accepted_as_json() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut bytes = [0; 8192];
            socket.read(&mut bytes).unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{}")
                .unwrap();
        });
        assert!(
            request(&base, "/models", None, &AtomicBool::new(false), 2000)
                .unwrap_err()
                .contains("Truncated")
        );
        server.join().unwrap();
    }
}
