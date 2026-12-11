//! A test host for the interface: the engine behind a small local web
//! server, in place of the Tauri shell.
//!
//! The interface built in `app/dist` is served as a web page, and its
//! commands arrive at `POST /api/call` and go to the same
//! [`flowgo_app::dispatch`] the shell calls. That lets the browser tests,
//! and anyone working on the interface without Windows, use the real engine
//! from an ordinary browser.
//!
//! ```sh
//! npm --prefix app run build
//! cargo run -p flowgo-app --example devhost -- --ui app/dist --data /tmp/flowgo-dev
//! ```
//!
//! This is a development tool and is not part of the app. It listens on
//! this computer only, and it answers a command only when the request
//! carries the header `x-flowgo-dev`, which a web page from elsewhere cannot
//! send without this server's permission, and it gives none.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

/// The largest request body that is read, in bytes.
const MAX_BODY: usize = 16 << 20;

struct Options {
    ui: PathBuf,
    data: PathBuf,
    port: u16,
}

fn options() -> Result<Options, String> {
    let mut ui = PathBuf::from("app/dist");
    let mut data = std::env::temp_dir().join("flowgo-devhost");
    let mut port = 4317;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--ui" => ui = value()?.into(),
            "--data" => data = value()?.into(),
            "--port" => port = value()?.parse().map_err(|e| format!("--port: {e}"))?,
            other => {
                return Err(format!(
                    "unknown option {other}; the options are --ui, --data and --port"
                ));
            }
        }
    }
    Ok(Options { ui, data, port })
}

fn main() -> ExitCode {
    let options = match options() {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    if !options.ui.join("index.html").is_file() {
        eprintln!(
            "{} has no index.html. Build the interface first: npm --prefix app run build",
            options.ui.display()
        );
        return ExitCode::from(2);
    }
    let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, options.port)) {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("port {} cannot be used: {e}", options.port);
            return ExitCode::FAILURE;
        }
    };
    let session = Arc::new(Session::new(SessionConfig::under(&options.data)));
    flowgo_app::assistant::server::serve(&session);
    let ui = Arc::new(options.ui);
    println!("FlowGo test host: http://127.0.0.1:{}", options.port);

    for stream in listener.incoming().flatten() {
        let session = Arc::clone(&session);
        let ui = Arc::clone(&ui);
        thread::spawn(move || {
            // A request that fails is that browser tab's problem, not the host's.
            let _ = serve(stream, &session, &ui);
        });
    }
    ExitCode::SUCCESS
}

struct Request {
    method: String,
    path: String,
    dev_header: bool,
    body: Vec<u8>,
}

fn read_request(stream: &TcpStream) -> std::io::Result<Option<Request>> {
    let mut reader = BufReader::new(stream.take(MAX_BODY as u64 + 65_536));
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Ok(None);
    };
    let method = method.to_owned();
    let path = target.split(['?', '#']).next().unwrap_or("/").to_owned();

    let mut length = 0usize;
    let mut dev_header = false;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line.trim_end().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap_or(0),
                "x-flowgo-dev" => dev_header = true,
                _ => {}
            }
        }
    }
    let mut body = vec![0; length.min(MAX_BODY)];
    reader.read_exact(&mut body)?;
    Ok(Some(Request {
        method,
        path,
        dev_header,
        body,
    }))
}

fn respond(mut stream: &TcpStream, status: &str, content_type: &str, body: &[u8]) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\ncache-control: no-store\r\nconnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()
}

fn serve(stream: TcpStream, session: &Session, ui: &Path) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let Some(request) = read_request(&stream)? else {
        return Ok(());
    };
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/api/call") => {
            if !request.dev_header {
                return respond(
                    &stream,
                    "403 Forbidden",
                    "text/plain",
                    b"missing x-flowgo-dev header",
                );
            }
            let (content_type, body) = call(session, &request.body);
            respond(&stream, "200 OK", content_type, &body)
        }
        ("GET", path) => match asset(ui, path) {
            Some((content_type, body)) => respond(&stream, "200 OK", content_type, &body),
            None => respond(&stream, "404 Not Found", "text/plain", b"not found"),
        },
        _ => respond(&stream, "405 Method Not Allowed", "text/plain", b"not allowed"),
    }
}

/// Runs one command. A JSON reply is wrapped as `{"ok": true, "value": …}`
/// or `{"ok": false, "error": …}`; a frame is sent as its bytes.
fn call(session: &Session, body: &[u8]) -> (&'static str, Vec<u8>) {
    let request: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let command = request["command"].as_str().unwrap_or_default();
    let reply = match dispatch(session, command, request["args"].clone()) {
        Ok(Reply::Frame(frame)) => return ("application/octet-stream", frame.to_bytes()),
        Ok(Reply::Json(value)) => json!({ "ok": true, "value": value }),
        Err(error) => json!({ "ok": false, "error": error }),
    };
    ("application/json", reply.to_string().into_bytes())
}

/// A file of the built interface. Only plain names below the folder are
/// served, so a request cannot climb out of it.
fn asset(ui: &Path, path: &str) -> Option<(&'static str, Vec<u8>)> {
    let relative = match path.trim_start_matches('/') {
        "" => "index.html",
        other => other,
    };
    let relative = Path::new(relative);
    if !relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let body = std::fs::read(ui.join(relative)).ok()?;
    let content_type = match relative.extension().and_then(|ext| ext.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("json") => "application/json",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    Some((content_type, body))
}
