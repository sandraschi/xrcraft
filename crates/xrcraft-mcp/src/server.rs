//! MCP stdio server: newline-delimited JSON-RPC 2.0 on stdin and stdout, logs on stderr only.
//! One tool per bus command: `overte.zone_spawn` is the tool `overte_zone_spawn`.

use serde_json::{json, Value};
use std::io::{BufRead, Write};
use xrcraft_core::{catalog, skills};

/// Protocol revision answered when the client does not name one.
const DEFAULT_PROTOCOL: &str = "2024-11-05";

/// Runs one catalog command and returns its result or an error message.
pub type Exec<'a> = dyn FnMut(&str, &Value) -> Result<Value, String> + 'a;

pub fn tool_name(id: &str) -> String {
    id.replace('.', "_")
}

fn tools() -> Value {
    Value::Array(
        catalog()
            .iter()
            .map(|c| {
                json!({
                    "name": tool_name(c.id),
                    "description": c.label,
                    "inputSchema": c.input_schema(),
                    "annotations": {
                        "readOnlyHint": c.read_only,
                        "destructiveHint": c.destructive,
                        "openWorldHint": c.id.starts_with("overte."),
                    },
                })
            })
            .collect(),
    )
}

fn resources() -> Value {
    Value::Array(
        skills()
            .iter()
            .map(|s| json!({ "uri": s.uri, "name": s.name, "description": s.description, "mimeType": "text/markdown" }))
            .collect(),
    )
}

fn read_resource(params: &Value) -> Result<Value, Value> {
    let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
    skills()
        .iter()
        .find(|s| s.uri == uri)
        .map(|s| json!({ "contents": [{ "uri": s.uri, "mimeType": "text/markdown", "text": s.text }] }))
        .ok_or_else(|| json!({ "code": -32002, "message": format!("resource not found: {uri}"), "data": { "uri": uri } }))
}

fn call(exec: &mut Exec, params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let empty = json!({});
    let args = params.get("arguments").unwrap_or(&empty);
    let outcome = match catalog().iter().find(|c| tool_name(c.id) == name) {
        Some(spec) => exec(spec.id, args),
        None => Err(format!("unknown tool '{name}'")),
    };
    match outcome {
        Ok(v) => json!({
            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string()) }],
            "structuredContent": if v.is_object() { v } else { json!({ "result": v }) },
            "isError": false,
        }),
        Err(e) => json!({
            "content": [{ "type": "text", "text": json!({ "success": false, "error": e }).to_string() }],
            "isError": true,
        }),
    }
}

/// Answer one message. Notifications (no id) get no answer.
pub fn handle(exec: &mut Exec, msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let empty = json!({});
    let params = msg.get("params").unwrap_or(&empty);
    let result = match method {
        "initialize" => json!({
            "protocolVersion": params.get("protocolVersion").and_then(Value::as_str).unwrap_or(DEFAULT_PROTOCOL),
            "capabilities": { "tools": {}, "resources": {} },
            "serverInfo": { "name": "xrcraft", "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => call(exec, params),
        "resources/list" => json!({ "resources": resources() }),
        "resources/templates/list" => json!({ "resourceTemplates": [] }),
        "resources/read" => match read_resource(params) {
            Ok(v) => v,
            Err(error) => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": error })),
        },
        other => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("method not found: {other}") },
            }))
        }
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// Serve until stdin closes. Returns the number of messages answered.
pub fn serve(input: impl BufRead, mut output: impl Write, exec: &mut Exec) -> std::io::Result<u64> {
    let mut answered = 0u64;
    eprintln!(
        "xrcraft-mcp: MCP stdio server ready ({} tools)",
        catalog().len()
    );
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(exec, &msg),
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("parse error: {e}") },
            })),
        };
        if let Some(reply) = reply {
            writeln!(output, "{reply}")?;
            output.flush()?;
            answered += 1;
        }
    }
    Ok(answered)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rpc(exec: &mut Exec, method: &str, params: Value) -> Value {
        handle(
            exec,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
        )
        .unwrap()
    }

    #[test]
    fn initialize_and_one_tool_per_command_with_safety_hints() {
        let mut exec = |_: &str, _: &Value| Ok(json!({}));
        let init = rpc(
            &mut exec,
            "initialize",
            json!({ "protocolVersion": "2025-06-18" }),
        );
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        let list = rpc(&mut exec, "tools/list", json!({}));
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), catalog().len());
        let by = |n: &str| tools.iter().find(|t| t["name"] == n).unwrap().clone();
        assert_eq!(
            by("overte_content_backup_restore")["annotations"]["destructiveHint"],
            true
        );
        assert_eq!(
            by("overte_permissions")["annotations"]["readOnlyHint"],
            true
        );
        assert!(tools
            .iter()
            .all(|t| !t["name"].as_str().unwrap().contains('.')));
        assert!(handle(
            &mut exec,
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
        )
        .is_none());
        assert_eq!(rpc(&mut exec, "nope", json!({}))["error"]["code"], -32601);
    }

    #[test]
    fn calls_route_to_the_command_and_errors_are_flagged() {
        let mut seen = Vec::new();
        let mut exec = |id: &str, _: &Value| {
            seen.push(id.to_string());
            if id == "overte.entity_delete" {
                Err("bridge_not_connected: none".to_string())
            } else {
                Ok(json!({ "ok": true }))
            }
        };
        let ok = rpc(
            &mut exec,
            "tools/call",
            json!({ "name": "craft_health", "arguments": {} }),
        );
        assert_eq!(ok["result"]["isError"], false);
        let bad = rpc(
            &mut exec,
            "tools/call",
            json!({ "name": "overte_entity_delete", "arguments": {} }),
        );
        assert_eq!(bad["result"]["isError"], true);
        assert!(bad["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("bridge_not_connected"));
        let unknown = rpc(&mut exec, "tools/call", json!({ "name": "make_coffee" }));
        assert_eq!(unknown["result"]["isError"], true);
        assert_eq!(seen, vec!["craft.health", "overte.entity_delete"]);
    }

    #[test]
    fn skill_resources_and_line_protocol() {
        let mut exec = |_: &str, _: &Value| Ok(json!({}));
        let read = rpc(
            &mut exec,
            "resources/read",
            json!({ "uri": "skill://xrcraft-overte/SKILL.md" }),
        );
        assert!(read["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Overte"));
        assert_eq!(
            rpc(&mut exec, "resources/read", json!({ "uri": "skill://x" }))["error"]["code"],
            -32002
        );
        let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\nnot json\n\n";
        let mut out = Vec::new();
        assert_eq!(serve(&input[..], &mut out, &mut exec).unwrap(), 2);
        let last: Value =
            serde_json::from_str(String::from_utf8(out).unwrap().lines().last().unwrap()).unwrap();
        assert_eq!(last["error"]["code"], -32700);
    }
}
