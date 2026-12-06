//! ResoniteLink session discovery: Resonite announces active ResoniteLink sessions as JSON
//! datagrams `{"sessionName", "sessionID", "linkPort"}` on UDP 12512 every ~10 s.

use crate::{ResoniteError, Result};
use serde_json::Value;
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::BTreeMap;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

pub const DISCOVERY_PORT: u16 = 12512;

/// Listen for announcements for `timeout` (12 s catches one cycle). Sessions are keyed by
/// `sessionID`; each gets `"from"` (the sender address, informational only: connect to
/// localhost with `linkPort`).
pub fn discover(timeout: Duration) -> Result<Vec<Value>> {
    discover_on(DISCOVERY_PORT, timeout)
}

pub(crate) fn discover_on(port: u16, timeout: Duration) -> Result<Vec<Value>> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
        .map_err(|e| ResoniteError::Unreachable(format!("udp socket: {e}")))?;
    // Resonite or another listener may hold the port too.
    let _ = socket.set_reuse_address(true);
    socket
        .bind(&SocketAddr::from(([0, 0, 0, 0], port)).into())
        .map_err(|e| ResoniteError::Unreachable(format!("cannot listen on UDP {port}: {e}")))?;
    let udp: UdpSocket = socket.into();
    let end = Instant::now() + timeout;
    let mut found: BTreeMap<String, Value> = BTreeMap::new();
    let mut buf = [0u8; 4096];
    while Instant::now() < end {
        let left = end
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(10));
        let _ = udp.set_read_timeout(Some(left));
        let Ok((n, from)) = udp.recv_from(&mut buf) else {
            continue;
        };
        let Ok(Value::Object(mut info)) = serde_json::from_slice::<Value>(&buf[..n]) else {
            continue;
        };
        let Some(id) = info
            .get("sessionID")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            continue;
        };
        if info.get("linkPort").and_then(Value::as_u64).is_none() {
            continue;
        }
        info.insert("from".into(), Value::String(from.ip().to_string()));
        found.insert(id, Value::Object(info));
    }
    Ok(found.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn collects_announcements_and_ignores_junk() {
        // A private port, so the test does not depend on (or disturb) a running Resonite.
        let port = 41000 + (std::process::id() % 2000) as u16;
        let sender = std::thread::spawn(move || {
            let s = UdpSocket::bind("127.0.0.1:0").unwrap();
            std::thread::sleep(Duration::from_millis(200));
            let to = ("127.0.0.1", port);
            for _ in 0..2 {
                s.send_to(b"not json", to).unwrap();
                s.send_to(
                    json!({ "sessionName": "no port", "sessionID": "x" })
                        .to_string()
                        .as_bytes(),
                    to,
                )
                .unwrap();
                s.send_to(
                    json!({ "sessionName": "Grid", "sessionID": "S-1", "linkPort": 30418 })
                        .to_string()
                        .as_bytes(),
                    to,
                )
                .unwrap();
            }
        });
        let found = discover_on(port, Duration::from_millis(900)).unwrap();
        sender.join().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0]["linkPort"], 30418);
        assert_eq!(found[0]["from"], "127.0.0.1");
    }
}
