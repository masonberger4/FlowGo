//! The assistant: its tools, the MCP tool server and the panel's chat.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use flowgo_app::assistant::{client, server};
use flowgo_app::{Reply, Session, SessionConfig, dispatch};
use serde_json::{Value, json};

const SAMPLE: &str = "fortessa_fcs3.0_float_be.fcs";

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../flowgo-fcs/tests/data/public")
        .join(name)
}

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "flowgo-assistant-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn call(session: &Session, command: &str, arguments: Value) -> Value {
    match dispatch(session, command, arguments) {
        Ok(Reply::Json(value)) => value,
        other => panic!("{command} gave {other:?}"),
    }
}

/// A session with a workspace holding one sample, and that sample's id.
fn workspace(name: &str) -> (Arc<Session>, u64, PathBuf) {
    let dir = scratch(name);
    let session = Arc::new(Session::new(SessionConfig::under(&dir)));
    call(
        &session,
        "workspace.create",
        json!({ "path": dir.join("w.flowgo") }),
    );
    call(&session, "samples.add", json!({ "paths": [fixture(SAMPLE)] }));
    let id = call(&session, "samples.list", json!({}))[0]["id"]
        .as_u64()
        .unwrap();
    (session, id, dir)
}

fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Sends one HTTP request to the tool server and reads the status and body.
fn http(port: u16, headers: &[(&str, &str)], body: &Value) -> (u16, Value) {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    let payload = body.to_string();
    let mut head = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n",
        payload.len()
    );
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(payload.as_bytes()).unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let (status, body) = client::parse_response(&raw).unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

fn wait_listening(session: &Session, port: u16) {
    let start = Instant::now();
    while call(session, "assistant.get", json!({}))["server"]["listening"] != json!(port) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the tool server did not start"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn settings_have_defaults_a_token_and_are_kept() {
    let dir = scratch("settings");
    let session = Session::new(SessionConfig::under(&dir));
    let view = call(&session, "assistant.get", json!({}));
    assert_eq!(view["settings"]["server_enabled"], false);
    assert_eq!(view["settings"]["chat_url"], "http://127.0.0.1:8642/v1");
    assert_eq!(view["settings"]["mode"], "agent");
    let token = view["settings"]["token"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 48);
    assert!(
        view["hermes_config"]
            .as_str()
            .unwrap()
            .contains(&format!("Bearer {token}"))
    );
    let code = view["claude_code_command"].as_str().unwrap();
    assert!(
        code.starts_with("claude mcp add --transport http --scope user flowgo http://127.0.0.1:4370/mcp")
    );
    assert!(code.contains(&format!("Authorization: Bearer {token}")));
    let desktop: Value = serde_json::from_str(view["claude_desktop_config"].as_str().unwrap()).unwrap();
    let flowgo = &desktop["mcpServers"]["flowgo"];
    assert_eq!(flowgo["command"], "npx");
    assert_eq!(flowgo["args"][2], "http://127.0.0.1:4370/mcp");
    assert_eq!(flowgo["env"]["FLOWGO_AUTH"], format!("Bearer {token}"));

    call(
        &session,
        "assistant.set",
        json!({ "model": "qwen3.8-27b", "mode": "direct", "port": 4999 }),
    );
    let again = Session::new(SessionConfig::under(&dir));
    let view = call(&again, "assistant.get", json!({}));
    assert_eq!(view["settings"]["model"], "qwen3.8-27b");
    assert_eq!(view["settings"]["mode"], "direct");
    assert_eq!(view["settings"]["token"], token.as_str());
    assert_eq!(view["mcp_url"], "http://127.0.0.1:4999/mcp");

    let refused = dispatch(
        &again,
        "assistant.set",
        json!({ "chat_url": "https://api.example.com/v1" }),
    );
    assert!(refused.is_err());
    let renewed = call(&again, "assistant.set", json!({ "new_token": true }));
    assert_ne!(renewed["settings"]["token"], token.as_str());
}

#[test]
fn tool_server_serves_flowgo_over_mcp() {
    let (session, sample, _dir) = workspace("server");
    let port = free_port();
    let view = call(
        &session,
        "assistant.set",
        json!({ "server_enabled": true, "port": port }),
    );
    let token = view["settings"]["token"].as_str().unwrap().to_string();
    let bearer = format!("Bearer {token}");
    let auth = [
        ("Authorization", bearer.as_str()),
        ("Accept", "application/json, text/event-stream"),
    ];
    server::serve(&session);
    wait_listening(&session, port);

    // No token, a wrong token and a web page are all refused.
    assert_eq!(http(port, &[], &json!({})).0, 401);
    assert_eq!(http(port, &[("Authorization", "Bearer nope")], &json!({})).0, 401);
    let page = [auth[0], ("Origin", "https://evil.example")];
    assert_eq!(http(port, &page, &json!({})).0, 403);

    let (status, init) = http(
        port,
        &auth,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } }),
    );
    assert_eq!(status, 200);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "flowgo");
    let (status, _) = http(
        port,
        &auth,
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    );
    assert_eq!(status, 202);

    let (_, list) = http(
        port,
        &auth,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    );
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for name in [
        "list_samples",
        "sample_parameters",
        "add_gate",
        "compute_stats",
        "undo",
        "save_flowjo_workspace",
    ] {
        assert!(names.contains(&name), "{name} missing from {names:?}");
    }

    let tool = |id: u64, name: &str, arguments: Value| {
        let (status, reply) = http(
            port,
            &auth,
            &json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } }),
        );
        assert_eq!(status, 200);
        let text = reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_string();
        (reply["result"]["isError"].as_bool().unwrap(), text)
    };

    let (error, text) = tool(3, "list_samples", json!({}));
    assert!(!error, "{text}");
    assert!(text.contains(SAMPLE));

    let (error, text) = tool(4, "sample_parameters", json!({ "sample": sample }));
    assert!(!error, "{text}");
    let parameters: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(parameters["parameters"][0]["position"], 0);
    assert!(parameters["parameters"][0]["name"].is_string());

    // An edit is an ordinary edit: in the gating tree and the undo history.
    let revision = call(&session, "workspace.state", json!({}))["revision"]
        .as_u64()
        .unwrap();
    let (error, text) = tool(
        5,
        "add_gate",
        json!({ "sample": sample, "name": "Everything", "gate": { "type": "rectangle", "x": 0, "y": 1, "x_range": {}, "y_range": {} } }),
    );
    assert!(!error, "{text}");
    let state = call(&session, "workspace.state", json!({}));
    assert!(state["revision"].as_u64().unwrap() > revision);
    assert!(state["undo"].is_string());
    let tree = call(&session, "gates.tree", json!({ "sample": sample }));
    let population = tree["populations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Everything")
        .unwrap()["id"]
        .clone();

    let (error, text) = tool(
        6,
        "compute_stats",
        json!({ "sample": sample, "requests": [{ "population": population, "stat": "count" }] }),
    );
    assert!(!error, "{text}");

    // Removing work waits for the person's OK.
    let (error, text) = tool(
        7,
        "remove_gates",
        json!({ "sample": sample, "ids": [population] }),
    );
    assert!(error);
    assert!(text.starts_with("Held back"), "{text}");
    assert_eq!(
        call(&session, "gates.tree", json!({ "sample": sample }))["populations"]
            .as_array()
            .unwrap()
            .len(),
        tree["populations"].as_array().unwrap().len()
    );
    let (error, text) = tool(
        8,
        "remove_gates",
        json!({ "sample": sample, "ids": [population], "confirmed": true }),
    );
    assert!(!error, "{text}");

    let (error, text) = tool(9, "no_such_tool", json!({}));
    assert!(error && text.contains("no tool"));

    let activity = call(&session, "assistant.activity", json!({ "after": 0 }));
    let entries = activity["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 7);
    assert!(entries.iter().all(|e| e["source"] == "mcp"));
    assert!(entries.iter().any(|e| e["held"] == true));
    let later = call(
        &session,
        "assistant.activity",
        json!({ "after": entries[5]["seq"] }),
    );
    assert_eq!(later["entries"].as_array().unwrap().len(), 1);

    // Turned off, it stops listening.
    call(&session, "assistant.set", json!({ "server_enabled": false }));
    let start = Instant::now();
    while TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the tool server did not stop"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn replacing_a_file_waits_for_ok() {
    let (session, _sample, dir) = workspace("files");
    let path = dir.join("out.wsp");
    let outcome =
        flowgo_app::assistant::tools::call(&session, "save_flowjo_workspace", json!({ "path": path }));
    assert!(!outcome.error, "{}", outcome.text);
    assert!(path.exists());
    let again =
        flowgo_app::assistant::tools::call(&session, "save_flowjo_workspace", json!({ "path": path }));
    assert!(again.held, "{}", again.text);
    let yes = flowgo_app::assistant::tools::call(
        &session,
        "save_flowjo_workspace",
        json!({ "path": path, "confirmed": true }),
    );
    assert!(!yes.error, "{}", yes.text);
}

/// A model server that answers each request with the next canned answer
/// and keeps the requests it was sent.
fn fake_model(answers: Vec<Value>) -> (u16, thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let mut seen = Vec::new();
        for (i, answer) in answers.into_iter().enumerate() {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            let mut line = String::new();
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            seen.push(serde_json::from_slice(&body).unwrap());
            let text = answer.to_string();
            let mut stream = stream;
            // The second answer comes chunked, as some servers send it.
            if i == 1 {
                let (a, b) = text.split_at(text.len() / 2);
                write!(stream, "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{a}\r\n{:x}\r\n{b}\r\n0\r\n\r\n", a.len(), b.len()).unwrap();
            } else {
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{text}",
                    text.len()
                )
                .unwrap();
            }
        }
        seen
    });
    (port, handle)
}

#[test]
fn direct_mode_runs_the_models_tool_calls() {
    let (session, _sample, _dir) = workspace("direct");
    let (port, model) = fake_model(vec![
        json!({ "choices": [{ "message": { "role": "assistant", "content": null, "tool_calls": [
            { "id": "c1", "type": "function", "function": { "name": "list_samples", "arguments": "{}" } }
        ] } }] }),
        json!({ "choices": [{ "message": { "role": "assistant", "content": "<think>count them</think>\nThere is 1 sample." } }] }),
    ]);
    call(
        &session,
        "assistant.set",
        json!({ "chat_url": format!("http://127.0.0.1:{port}/v1"), "mode": "direct", "model": "qwen" }),
    );
    let reply = call(
        &session,
        "assistant.chat",
        json!({ "messages": [{ "role": "user", "content": "How many samples?" }] }),
    );
    assert_eq!(reply["content"], "There is 1 sample.");
    assert_eq!(reply["tool_calls"], 1);
    let seen = model.join().unwrap();
    assert_eq!(seen[0]["model"], "qwen");
    assert!(seen[0]["tools"].as_array().unwrap().len() > 20);
    let tool_message = seen[1]["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(tool_message["role"], "tool");
    assert!(tool_message["content"].as_str().unwrap().contains(SAMPLE));
    let activity = call(&session, "assistant.activity", json!({}));
    assert_eq!(activity["entries"][0]["source"], "panel");
}

#[test]
fn agent_mode_sends_no_tools_and_reports_an_unreachable_agent() {
    let (session, _sample, _dir) = workspace("agent");
    let (port, model) = fake_model(vec![
        json!({ "choices": [{ "message": { "role": "assistant", "content": "Done." } }] }),
    ]);
    call(
        &session,
        "assistant.set",
        json!({ "chat_url": format!("http://127.0.0.1:{port}/v1"), "api_key": "k" }),
    );
    let reply = call(
        &session,
        "assistant.chat",
        json!({ "messages": [{ "role": "user", "content": "Gate it." }] }),
    );
    assert_eq!(reply["content"], "Done.");
    let seen = model.join().unwrap();
    assert!(seen[0].get("tools").is_none());
    assert_eq!(seen[0]["messages"][0]["role"], "system");

    call(
        &session,
        "assistant.set",
        json!({ "chat_url": format!("http://127.0.0.1:{}/v1", free_port()) }),
    );
    let error = dispatch(
        &session,
        "assistant.chat",
        json!({ "messages": [{ "role": "user", "content": "Hi" }] }),
    )
    .unwrap_err();
    assert!(error.message.contains("cannot reach"), "{}", error.message);
}

#[test]
fn urls_are_read() {
    let url = client::Url::parse("http://127.0.0.1:8642/v1/chat/completions").unwrap();
    assert_eq!(
        (url.host.as_str(), url.port, url.path.as_str()),
        ("127.0.0.1", 8642, "/v1/chat/completions")
    );
    let url = client::Url::parse("http://gpu-box/v1").unwrap();
    assert_eq!((url.host.as_str(), url.port), ("gpu-box", 80));
    assert!(client::Url::parse("https://x/v1").is_err());
}

/// Claude (Claude Code, Claude Desktop) takes a tool only when its name is
/// 1 to 64 letters, digits, `_` or `-` and its input schema is an object.
#[test]
fn tools_meet_claudes_rules() {
    let tools = flowgo_app::assistant::tools::mcp_list();
    for tool in tools.as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        assert!(
            !name.is_empty()
                && name.len() <= 64
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
            "{name}"
        );
        assert_eq!(tool["inputSchema"]["type"], "object", "{name}");
        assert!(!tool["description"].as_str().unwrap().is_empty(), "{name}");
    }
}

/// A skill may only name tools and arguments that exist, and fits the
/// limits of the agents that read it as a file.
#[test]
fn skills_match_the_tools() {
    use flowgo_app::assistant::{skills, tools};
    let list = tools::tools();
    let mut words: Vec<String> = Vec::new();
    for tool in &list {
        words.push(tool.name.to_owned());
        if let Some(properties) = tool.schema["properties"].as_object() {
            words.extend(properties.keys().cloned());
        }
    }
    for skill in skills::ALL {
        assert!(skill.text.starts_with(&format!("---\nname: {}\n", skill.name)));
        let description = skill.description();
        // Hermes Agent shows the first 60 characters in its index.
        assert!((10..=60).contains(&description.len()), "{description}");
        assert!(skill.text.len() < 8_000, "{} is long", skill.name);
        assert!(skill.title() != skill.name);
        // Every tool it says to call, and every skill it points to.
        for part in skill.body().split('`').skip(1).step_by(2) {
            if part.starts_with("flowgo-") {
                assert!(skills::find(part).is_some(), "{}: {part}", skill.name);
            }
        }
        for called in skill.body().split("all `").skip(1) {
            let name = called.split('`').next().unwrap();
            assert!(
                list.iter().any(|tool| tool.name == name),
                "{}: no tool {name}",
                skill.name
            );
        }
        // Every argument written as `name: value`.
        for part in skill.body().split('`').skip(1).step_by(2) {
            if let Some((name, _)) = part.split_once(": ")
                && !["use", "stain", "calculated"].contains(&name)
                && !part.contains('\n')
            {
                assert!(
                    words.iter().any(|word| word == name),
                    "{}: no argument {part}",
                    skill.name
                );
            }
        }
    }
}

#[test]
fn skills_are_served_and_saved_as_files() {
    use flowgo_app::assistant::{call_tool, mcp, skills};
    let (session, _sample, dir) = workspace("skills");
    let ask = |method: &str, params: Value| {
        mcp::handle(
            &session,
            json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
        )
        .unwrap()
    };
    let prompts = ask("prompts/list", json!({}));
    let prompts = prompts["result"]["prompts"].as_array().unwrap();
    assert_eq!(prompts.len(), skills::ALL.len());
    for prompt in prompts {
        let name = prompt["name"].as_str().unwrap();
        let got = ask("prompts/get", json!({ "name": name }));
        let text = got["result"]["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(text.starts_with("# "), "{text}");
        let read = call_tool(&session, "mcp", "read_skill", json!({ "name": name }));
        assert!(!read.error);
        let read: Value = serde_json::from_str(&read.text).unwrap();
        assert_eq!(read["procedure"], text);
    }
    assert_eq!(
        ask("prompts/get", json!({ "name": "none" }))["error"]["code"],
        -32602
    );
    assert!(!call_tool(&session, "mcp", "read_skill", json!({ "name": "gate-plate" })).error);
    let unknown = call_tool(&session, "mcp", "read_skill", json!({}));
    assert!(unknown.error && unknown.text.contains("flowgo-gate-plate"));

    let out = dir.join("out");
    let saved = call(&session, "assistant.skills_save", json!({ "folder": out }));
    assert_eq!(saved["skills"], skills::ALL.len());
    let folder = PathBuf::from(saved["folder"].as_str().unwrap());
    let file = folder.join("flowgo-gate-plate").join("SKILL.md");
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .starts_with("---\nname: flowgo-gate-plate\n")
    );
    // Saving again is fine, unless a file was edited in between.
    call(&session, "assistant.skills_save", json!({ "folder": out }));
    fs::write(&file, "mine").unwrap();
    let error = dispatch(&session, "assistant.skills_save", json!({ "folder": out })).unwrap_err();
    assert!(error.message.contains("was changed"), "{}", error.message);
    assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
}
