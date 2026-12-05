//! Overte driver for XRCraft.
//!
//! Two channels reach an Overte domain:
//! - [`domain::DomainAdmin`]: the domain-server's admin HTTP API (port 40100 by default):
//!   node list, settings, content backups, permissions. Every write is read back, because the
//!   domain answers `{"status": "success"}` even to writes it drops (found live 2026-12-04).
//! - [`hub::Hub`]: a local HTTP + WebSocket endpoint. It serves `assets/overte-bridge.js`; the
//!   domain runs that script headless as a persistent script on an assignment-client
//!   ("agent" bridge), or a user loads it in the desktop client ("interface" bridge). Both
//!   connect back here and carry entity commands.
//!
//! Ported from sandraschi/overte-mcp v0.3.0 (Python), where these paths are verified live.

pub mod domain;
pub mod hub;
pub mod scene;
pub mod zone;

use serde_json::{json, Map, Value};

/// Everything that can go wrong talking to Overte. Messages start with a stable code.
#[derive(Debug, thiserror::Error)]
pub enum OverteError {
    #[error("domain_unreachable: {0}")]
    Unreachable(String),
    #[error("domain_auth: the domain-server admin API returned 401; set OVERTE_ADMIN_USER and OVERTE_ADMIN_PASSWORD")]
    Auth,
    #[error("domain_http: {0}")]
    Http(String),
    #[error("not_applied: {0}")]
    NotApplied(String),
    #[error("bridge_not_connected: no Overte bridge is connected. Headless: run overte.bridge_install with a domain-server and an assignment-client running. Desktop: load the bridge URL from overte.bridge_status in Interface.")]
    NoBridge,
    #[error("needs_interface_bridge: {0}")]
    NeedsInterface(String),
    #[error("bridge_error: {0}")]
    Bridge(String),
    #[error("invalid: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, OverteError>;

/// `[x, y, z]` from a JSON array of three numbers.
pub fn vec3_arg(v: &Value, what: &str) -> Result<[f64; 3]> {
    let arr = v
        .as_array()
        .filter(|a| a.len() == 3)
        .ok_or_else(|| OverteError::Invalid(format!("{what} must be [x, y, z]")))?;
    let mut out = [0.0; 3];
    for (slot, item) in out.iter_mut().zip(arr) {
        *slot = item
            .as_f64()
            .ok_or_else(|| OverteError::Invalid(format!("{what} must hold numbers")))?;
    }
    Ok(out)
}

/// Overte's `{x, y, z}` vector.
pub fn vec3(v: [f64; 3]) -> Value {
    json!({ "x": v[0], "y": v[1], "z": v[2] })
}

/// 0.0-1.0 RGB to Overte's byte-range `{red, green, blue}`.
pub fn rgb01(v: [f64; 3]) -> Value {
    let byte = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    json!({ "red": byte(v[0]), "green": byte(v[1]), "blue": byte(v[2]) })
}

/// Merge `extra` (if an object) into `props`, overriding on conflict.
pub fn merge_extra(props: &mut Map<String, Value>, extra: Option<&Value>) {
    if let Some(Value::Object(extra)) = extra {
        for (k, v) in extra {
            props.insert(k.clone(), v.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_clamps_and_rounds() {
        assert_eq!(
            rgb01([0.0, 0.5, 2.0]),
            json!({ "red": 0, "green": 128, "blue": 255 })
        );
    }

    #[test]
    fn vec3_arg_rejects_wrong_shapes() {
        assert!(vec3_arg(&json!([1, 2, 3]), "p").is_ok());
        assert!(vec3_arg(&json!([1, 2]), "p").is_err());
        assert!(vec3_arg(&json!(["a", 2, 3]), "p").is_err());
        assert!(vec3_arg(&json!({ "x": 1 }), "p").is_err());
    }
}
