//! FlowGo's tools over MCP: the JSON-RPC messages of the Model Context
//! Protocol, without the transport (see [`super::server`]).

use serde_json::{Value, json};

use crate::Session;

/// Protocol versions this server speaks, newest first.
pub const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Answers one JSON-RPC message, or a batch. `None` for notifications,
/// which get no answer.
pub fn handle(session: &Session, message: Value) -> Option<Value> {
    if let Value::Array(batch) = message {
        let answers: Vec<Value> = batch.into_iter().filter_map(|m| handle_one(session, m)).collect();
        return (!answers.is_empty()).then_some(Value::Array(answers));
    }
    handle_one(session, message)
}

fn handle_one(session: &Session, message: Value) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("");
            let version = VERSIONS
                .iter()
                .find(|v| **v == asked)
                .copied()
                .unwrap_or(VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false }, "prompts": { "listChanged": false } },
                "serverInfo": { "name": "flowgo", "title": "FlowGo", "version": session.config.version },
                "instructions": "FlowGo's open workspace. Before a whole job, such as unmixing or gating a plate, read its skill with read_skill and follow it. Find sample ids with list_samples and parameter positions with sample_parameters. Tools that take samples also take plate, group or name_contains in their place. Long lists come in pages: pass next_offset as offset for the next one. Edits show on screen and are in FlowGo's undo history; wrap a job of several edits in begin_job and end_job so that one undo takes it back. A held-back step needs the person's yes, then confirmed: true."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": super::tools::mcp_list() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = params.get("arguments").cloned().unwrap_or(Value::Null);
            let outcome = super::call_tool(session, "mcp", name, arguments);
            let mut content = vec![json!({ "type": "text", "text": outcome.text })];
            if let Some(png) = &outcome.image {
                content.push(json!({
                    "type": "image",
                    "data": flowgo_layout::vector::base64(png),
                    "mimeType": "image/png"
                }));
            }
            Ok(json!({ "content": content, "isError": outcome.error }))
        }
        "resources/list" => Ok(json!({ "resources": [] })),
        "prompts/list" => Ok(json!({
            "prompts": super::skills::ALL
                .iter()
                .map(|skill| json!({ "name": skill.name, "title": skill.title(), "description": skill.description() }))
                .collect::<Vec<_>>()
        })),
        "prompts/get" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            match super::skills::find(name) {
                Some(skill) => Ok(json!({
                    "description": skill.description(),
                    "messages": [{ "role": "user", "content": { "type": "text", "text": skill.body() } }]
                })),
                None => Err((-32602, format!("FlowGo has no skill {name}."))),
            }
        }
        _ => Err((-32601, format!("FlowGo has no method {method}."))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    })
}
