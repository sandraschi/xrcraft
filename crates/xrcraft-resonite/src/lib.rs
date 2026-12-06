//! Resonite driver for XRCraft, over ResoniteLink (built into Resonite, protocol 0.13.1).
//!
//! The session host enables ResoniteLink (Sessions > Enable ResoniteLink in the desktop
//! client). Resonite then announces the session on UDP 12512 every ~10 s with its link port;
//! the port is random per session on Steam clients, so [`discover`] instead of guessing. The
//! link answers on loopback only (the announcement may carry another adapter's address), so
//! [`link::Client`] always connects to `localhost:<port>`.
//!
//! Wire format (verified live by sandraschi/resonite-mcp, 2026-07/09):
//! out `{"$type": "<message>", "messageId": "<id>", ...}`,
//! in `{"$type": "<response>", "sourceMessageId": "<id>", "success": bool, "errorInfo": ...}`.
//! Values are typed: `{"$type": "float3", "value": {...}}`, references
//! `{"$type": "reference", "targetId": "..."}`, lists `{"$type": "list", "elements": [...]}`.
//!
//! Known limits carried over from resonite-mcp: no template or file spawning (VRM/GLB/FBX)
//! in the protocol; mesh-JSON UVs are dropped by the running importer; a full-subtree
//! `getSlot` (depth -1) kills the connection, so depth is capped here.

pub mod build;
pub mod discover;
pub mod link;

use serde_json::{json, Map, Value};

pub use discover::discover;

#[derive(Debug, thiserror::Error)]
pub enum ResoniteError {
    #[error("resonite_not_connected: no ResoniteLink connection; run resonite.connect (Resonite running, hosting a session with ResoniteLink enabled)")]
    NotConnected,
    #[error("resonite_unreachable: {0}")]
    Unreachable(String),
    #[error("resonite_link_error: {0}")]
    Link(String),
    #[error("resonite_timeout: {0}")]
    Timeout(String),
    #[error("invalid: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, ResoniteError>;

/// A typed value: `{"$type": ty, "value": v}`.
pub fn val(ty: &str, v: Value) -> Value {
    json!({ "$type": ty, "value": v })
}

/// A reference to a slot, component or member.
pub fn reference(id: &str) -> Value {
    json!({ "$type": "reference", "targetId": id })
}

/// A list member (e.g. `MeshRenderer.Materials`).
pub fn list(elements: Vec<Value>) -> Value {
    json!({ "$type": "list", "elements": elements })
}

/// `{x, y, z}` from `[x, y, z]`.
pub fn xyz(v: [f64; 3]) -> Value {
    json!({ "x": v[0], "y": v[1], "z": v[2] })
}

/// Best-effort typed encoding of a plain JSON value, like resonite-mcp's `rl_auto`.
/// Already-typed values (with `$type`) pass through; guessing anything else fails.
pub fn auto(v: &Value) -> Result<Value> {
    Ok(match v {
        Value::Object(o) if o.contains_key("$type") => v.clone(),
        Value::Object(o) => {
            let mut keys: Vec<&str> = o.keys().map(String::as_str).collect();
            keys.sort_unstable();
            match keys.as_slice() {
                ["x", "y", "z"] => val("float3", v.clone()),
                ["w", "x", "y", "z"] => val("float4", v.clone()),
                ["a", "b", "g", "r"] => val("colorX", v.clone()),
                _ => {
                    return Err(ResoniteError::Invalid(format!(
                        "cannot guess the Resonite type of an object with keys {keys:?}; give {{\"$type\": ..., \"value\": ...}}"
                    )))
                }
            }
        }
        Value::Bool(_) => val("bool", v.clone()),
        Value::Number(n) if n.is_i64() || n.is_u64() => val("int", v.clone()),
        Value::Number(_) => val("float", v.clone()),
        Value::String(_) => val("string", v.clone()),
        _ => {
            return Err(ResoniteError::Invalid(
                "cannot encode null or arrays as a member; give {\"$type\": ..., ...}".into(),
            ))
        }
    })
}

/// Encode every member of `{name: value}` with [`auto`].
pub fn members(m: &Map<String, Value>) -> Result<Map<String, Value>> {
    m.iter().map(|(k, v)| Ok((k.clone(), auto(v)?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_encodes_primitives_vectors_colors_and_passes_typed_values() {
        assert_eq!(
            auto(&json!(true)).unwrap(),
            json!({ "$type": "bool", "value": true })
        );
        assert_eq!(auto(&json!(3)).unwrap()["$type"], "int");
        assert_eq!(auto(&json!(1.5)).unwrap()["$type"], "float");
        assert_eq!(auto(&json!("hi")).unwrap()["$type"], "string");
        assert_eq!(
            auto(&json!({ "x": 1, "y": 2, "z": 3 })).unwrap()["$type"],
            "float3"
        );
        assert_eq!(
            auto(&json!({ "r": 1, "g": 0, "b": 0, "a": 1 })).unwrap()["$type"],
            "colorX"
        );
        let typed = json!({ "$type": "floatQ", "value": { "x": 0, "y": 0, "z": 0, "w": 1 } });
        assert_eq!(auto(&typed).unwrap(), typed);
        assert!(auto(&json!({ "u": 1 })).is_err());
        assert!(auto(&json!([1, 2])).is_err());
        assert!(auto(&Value::Null).is_err());
    }
}
