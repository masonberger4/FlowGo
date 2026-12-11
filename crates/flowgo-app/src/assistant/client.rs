//! A small HTTP/1.1 client for the panel's model endpoint.
//!
//! The endpoint is a server on this computer or the local network (Hermes
//! Agent's API server, Ollama, LM Studio, llama.cpp, vLLM), so plain
//! `http://` is all it needs and FlowGo takes on no TLS library for it.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde_json::Value;

use crate::AppError;

/// The largest answer read, in bytes.
const MAX_ANSWER: u64 = 32 << 20;

/// An `http://` address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    /// The host name or address.
    pub host: String,
    /// The port.
    pub port: u16,
    /// The path, starting with `/`.
    pub path: String,
}

impl Url {
    /// Reads an `http://host[:port]/path` address.
    pub fn parse(text: &str) -> Result<Url, AppError> {
        let Some(rest) = text.trim().strip_prefix("http://") else {
            return Err(AppError::invalid(
                "The assistant's address must start with http:// and point at a model server on this computer or your network, such as http://127.0.0.1:8642/v1.",
            ));
        };
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], rest[i..].to_string()),
            None => (rest, "/".to_string()),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !host.ends_with(']') || authority.starts_with('[') => (
                host.to_string(),
                port.parse()
                    .map_err(|_| AppError::invalid(format!("{port} is not a port number.")))?,
            ),
            _ => (authority.to_string(), 80),
        };
        if host.is_empty() {
            return Err(AppError::invalid("The assistant's address has no host."));
        }
        Ok(Url { host, port, path })
    }
}

/// Sends `body` as JSON with POST and reads the JSON answer.
pub fn post_json(url: &Url, api_key: &str, body: &Value, timeout: Duration) -> Result<Value, AppError> {
    let unreachable = |e: std::io::Error| {
        AppError::new(
            "assistant",
            format!(
                "FlowGo cannot reach the assistant at {}:{} ({e}). Check that Hermes Agent's API server (hermes gateway) or your model server is running, and the address in the Assistant settings.",
                url.host, url.port
            ),
        )
    };
    let address = (url.host.as_str(), url.port)
        .to_socket_addrs()
        .map_err(unreachable)?
        .next()
        .ok_or_else(|| unreachable(std::io::Error::other("no address")))?;
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(10)).map_err(unreachable)?;
    stream.set_read_timeout(Some(timeout)).map_err(unreachable)?;
    stream
        .set_write_timeout(Some(Duration::from_secs(30)))
        .map_err(unreachable)?;
    let payload = body.to_string();
    let mut head = format!(
        "POST {} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\nUser-Agent: FlowGo\r\n",
        url.path,
        url.host,
        url.port,
        payload.len()
    );
    if !api_key.is_empty() {
        head.push_str(&format!("Authorization: Bearer {api_key}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).map_err(unreachable)?;
    stream.write_all(payload.as_bytes()).map_err(unreachable)?;
    let mut raw = Vec::new();
    stream.take(MAX_ANSWER).read_to_end(&mut raw).map_err(|e| {
        if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) {
            AppError::new(
                "assistant",
                format!("The assistant did not answer within {} seconds. A longer limit can be set in the Assistant settings.", timeout.as_secs()),
            )
        } else {
            unreachable(e)
        }
    })?;
    let (status, body) = parse_response(&raw)?;
    let value: Value = serde_json::from_slice(&body).map_err(|_| {
        AppError::new(
            "assistant",
            format!(
                "The assistant answered with status {status} and something other than JSON: {}",
                String::from_utf8_lossy(&body)
                    .chars()
                    .take(300)
                    .collect::<String>()
            ),
        )
    })?;
    if !(200..300).contains(&status) {
        let detail = value
            .pointer("/error/message")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| value.to_string());
        return Err(AppError::new(
            "assistant",
            format!("The assistant refused the request (status {status}): {detail}"),
        ));
    }
    Ok(value)
}

/// Splits a whole HTTP response into its status and body, undoing chunked
/// transfer encoding.
pub fn parse_response(raw: &[u8]) -> Result<(u16, Vec<u8>), AppError> {
    let bad = || {
        AppError::new(
            "assistant",
            "The assistant's answer is not a well-formed HTTP response.",
        )
    };
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(bad)?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let body = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(bad)?;
    let chunked = lines.any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    if !chunked {
        return Ok((status, body.to_vec()));
    }
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let end = rest.windows(2).position(|w| w == b"\r\n").ok_or_else(bad)?;
        let size_text = String::from_utf8_lossy(&rest[..end]);
        let size =
            usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16).map_err(|_| bad())?;
        rest = &rest[end + 2..];
        if size == 0 {
            break;
        }
        if rest.len() < size {
            return Err(bad());
        }
        out.extend_from_slice(&rest[..size]);
        rest = rest.get(size + 2..).unwrap_or(&[]);
    }
    Ok((status, out))
}
