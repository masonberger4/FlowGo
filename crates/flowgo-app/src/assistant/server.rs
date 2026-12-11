//! The tool server: MCP over HTTP ("Streamable HTTP") on 127.0.0.1.
//!
//! It answers `POST /mcp` with JSON and nothing else. It listens only on
//! this computer, answers only requests that carry the token from the
//! Assistant settings, and refuses requests from web pages (an `Origin`
//! that is not this computer) and requests for another host name, which
//! keeps a web page from reaching it through DNS rebinding.
//!
//! [`serve`] starts a thread that keeps the server in step with the
//! settings: it listens while the server is turned on, on the port set,
//! and stops when it is turned off.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use super::ServerStatus;
use crate::Session;

/// The largest request body read, in bytes.
const MAX_BODY: usize = 4 << 20;

/// How often the thread looks at the settings and for new connections.
const TICK: Duration = Duration::from_millis(100);

/// Starts the tool server's thread. It ends when the session is dropped.
pub fn serve(session: &Arc<Session>) {
    let weak = Arc::downgrade(session);
    let _ = thread::Builder::new()
        .name("flowgo-assistant".into())
        .spawn(move || supervise(&weak));
}

fn set_status(session: &Session, status: ServerStatus) {
    *session
        .assistant
        .server
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = status;
}

fn supervise(weak: &Weak<Session>) {
    let mut bound: Option<(u16, TcpListener)> = None;
    let mut failed_port: Option<u16> = None;
    loop {
        let Some(session) = weak.upgrade() else { return };
        let settings = session.assistant.settings();
        let wanted = settings.server_enabled.then_some(settings.port);
        if bound.as_ref().map(|(port, _)| *port) != wanted {
            bound = None;
            if wanted.is_none() {
                failed_port = None;
                set_status(&session, ServerStatus::default());
            }
        }
        if let (None, Some(port)) = (&bound, wanted)
            && failed_port != Some(port)
        {
            match TcpListener::bind((Ipv4Addr::LOCALHOST, port))
                .and_then(|l| l.set_nonblocking(true).map(|()| l))
            {
                Ok(listener) => {
                    failed_port = None;
                    bound = Some((port, listener));
                    set_status(
                        &session,
                        ServerStatus {
                            listening: Some(port),
                            problem: None,
                        },
                    );
                }
                Err(e) => {
                    failed_port = Some(port);
                    set_status(
                        &session,
                        ServerStatus {
                            listening: None,
                            problem: Some(format!(
                                "Port {port} cannot be used ({e}). Pick another in the Assistant settings."
                            )),
                        },
                    );
                }
            }
        }
        if let Some((_, listener)) = &bound {
            while let Ok((stream, _)) = listener.accept() {
                let session = Arc::clone(&session);
                let _ = thread::Builder::new()
                    .name("flowgo-assistant-call".into())
                    .spawn(move || {
                        let _ = answer(&session, stream);
                    });
            }
        }
        drop(session);
        thread::sleep(TICK);
    }
}

/// One HTTP request read from a connection.
#[derive(Debug, Default)]
pub struct Request {
    /// The method.
    pub method: String,
    /// The path.
    pub path: String,
    /// The headers, names in lower case.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

fn read_request(stream: &TcpStream) -> std::io::Result<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let mut request = Request {
        method: parts.next().unwrap_or("").to_string(),
        path: parts.next().unwrap_or("").to_string(),
        ..Request::default()
    };
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            request
                .headers
                .push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
        if request.headers.len() > 100 {
            return Err(std::io::Error::other("too many headers"));
        }
    }
    let length: usize = request
        .header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if length > MAX_BODY {
        return Err(std::io::Error::other("body too large"));
    }
    request.body = vec![0; length];
    reader.read_exact(&mut request.body)?;
    Ok(request)
}

/// Whether `value` names this computer, with or without a port.
fn local(value: &str) -> bool {
    let host = value.trim_start_matches("http://");
    let host = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// The status and JSON body for one request.
pub fn respond(session: &Session, request: &Request) -> (u16, Option<Value>) {
    let refuse = |status, message: &str| (status, Some(json!({ "error": message })));
    if request.header("host").is_some_and(|h| !local(h)) {
        return refuse(403, "FlowGo's tool server answers only for 127.0.0.1.");
    }
    if request.header("origin").is_some_and(|o| !local(o)) {
        return refuse(403, "FlowGo's tool server does not answer web pages.");
    }
    let token = session.assistant.settings().token;
    let sent = request
        .header("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !constant_time_eq(sent.trim().as_bytes(), token.as_bytes()) {
        return refuse(
            401,
            "Send the token from FlowGo's Assistant settings as Authorization: Bearer <token>.",
        );
    }
    if request.path.split('?').next() != Some("/mcp") {
        return refuse(404, "FlowGo's tools are at /mcp.");
    }
    if request.method != "POST" {
        return refuse(405, "FlowGo's tool server answers POST only.");
    }
    let Ok(message) = serde_json::from_slice::<Value>(&request.body) else {
        return (
            400,
            Some(
                json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "The body is not JSON." } }),
            ),
        );
    };
    match super::mcp::handle(session, message) {
        Some(answer) => (200, Some(answer)),
        None => (202, None),
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn answer(session: &Session, mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let request = read_request(&stream)?;
    let (status, body) = respond(session, &request);
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Method Not Allowed",
    };
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if !body.is_empty() {
        head.push_str("Content-Type: application/json\r\n");
    }
    if status == 405 {
        head.push_str("Allow: POST\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}
