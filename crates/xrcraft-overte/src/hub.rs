//! Bridge hub: one local port that serves the bridge script over HTTP and accepts the
//! bridges' WebSocket connections.
//!
//! Two bridges can be connected at once:
//! - `agent`: headless, a domain persistent script on an assignment-client. Sees the whole
//!   world and may create entities; has no avatar.
//! - `interface`: loaded in the Overte desktop client; has `MyAvatar`.
//!
//! World edits go to the agent when it is there. Avatar calls and server-script status go to
//! Interface only: `Entities.getServerScriptStatus` needs `EntityScriptClient`, which agents do
//! not have, and calling it there crashes the agent (seen live on Overte 2026.10.1).
//!
//! The served script carries `?token=` in its WebSocket URL and connections without it are
//! refused. That keeps stale bridge copies out; it is not authentication against anyone who
//! can already fetch the script from this port.
//!
//! Plain threads, no async runtime: one thread accepts, one thread per connection. A bridge
//! connection thread owns its socket and alternates between sending queued commands and
//! reading replies with a short read timeout.

use crate::{OverteError, Result};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The bridge script, with the placeholder URL the hub rewrites when serving it.
pub const BRIDGE_JS: &str = include_str!("../assets/overte-bridge.js");
const WS_PLACEHOLDER: &str = "ws://localhost:14119/api/overte/ws";
pub const BRIDGE_ROUTE: &str = "/bridge/overte-bridge.js";
pub const WS_ROUTE: &str = "/api/overte/ws";

/// Actions only the Interface bridge can answer.
pub const INTERFACE_ONLY: [&str; 2] = ["get_avatar", "server_script_status"];

enum Out {
    Text(String),
    Close,
}

struct Conn {
    id: u64,
    info: Map<String, Value>,
    tx: Sender<Out>,
}

impl Conn {
    fn mode(&self) -> Option<&str> {
        self.info.get("mode").and_then(Value::as_str)
    }
}

#[derive(Default)]
struct State {
    conns: Vec<Conn>,
    pending: HashMap<String, Sender<Value>>,
}

struct Inner {
    token: String,
    addr: SocketAddr,
    state: Mutex<State>,
    next: AtomicU64,
}

/// Handle to a running hub. Cheap to clone.
#[derive(Clone)]
pub struct Hub {
    inner: Arc<Inner>,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    // A panicking connection thread must not take the hub down with it.
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Hub {
    /// Bind and start accepting. Port 0 picks a free port (tests).
    pub fn start(bind: SocketAddr, token: String) -> std::io::Result<Hub> {
        let listener = TcpListener::bind(bind)?;
        let addr = listener.local_addr()?;
        let hub = Hub {
            inner: Arc::new(Inner {
                token,
                addr,
                state: Mutex::new(State::default()),
                next: AtomicU64::new(1),
            }),
        };
        let h = hub.clone();
        std::thread::Builder::new()
            .name("xrcraft-hub-accept".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let h = h.clone();
                    let _ = std::thread::Builder::new()
                        .name("xrcraft-hub-conn".into())
                        .spawn(move || h.handle(stream));
                }
            })?;
        Ok(hub)
    }

    pub fn addr(&self) -> SocketAddr {
        self.inner.addr
    }

    pub fn token(&self) -> &str {
        &self.inner.token
    }

    /// The URL the domain's assignment-client fetches the bridge from (same host).
    pub fn script_url(&self) -> String {
        format!("http://127.0.0.1:{}{BRIDGE_ROUTE}", self.inner.addr.port())
    }

    /// The bridge script with its WebSocket URL pointed at `host` and carrying the token.
    pub fn script_for_host(&self, host: &str) -> String {
        BRIDGE_JS.replace(
            WS_PLACEHOLDER,
            &format!("ws://{host}{WS_ROUTE}?token={}", self.inner.token),
        )
    }

    pub fn connected(&self) -> bool {
        !lock(&self.inner.state).conns.is_empty()
    }

    pub fn has(&self, mode: &str) -> bool {
        lock(&self.inner.state)
            .conns
            .iter()
            .any(|c| c.mode() == Some(mode))
    }

    /// `{connected, bridge (primary), bridges: {mode: info}, script_url}`.
    pub fn status(&self) -> Value {
        let st = lock(&self.inner.state);
        let mut bridges = Map::new();
        for c in &st.conns {
            if let Some(m) = c.mode() {
                bridges.insert(m.to_string(), Value::Object(c.info.clone()));
            }
        }
        let primary = bridges
            .get("agent")
            .or_else(|| bridges.get("interface"))
            .cloned()
            .or_else(|| st.conns.first().map(|c| Value::Object(c.info.clone())))
            .unwrap_or(Value::Null);
        json!({
            "connected": !st.conns.is_empty(),
            "bridge": primary,
            "bridges": bridges,
            "script_url": self.script_url(),
        })
    }

    /// Wait until a bridge in `mode` (or any mode) has said hello.
    pub fn wait_for(&self, mode: Option<&str>, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        loop {
            let ok = {
                let st = lock(&self.inner.state);
                st.conns
                    .iter()
                    .any(|c| c.mode().is_some() && mode.is_none_or(|m| c.mode() == Some(m)))
            };
            if ok {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Send one command to the right bridge and wait for its reply. A reply with a status
    /// other than "success" becomes an error carrying the bridge's message.
    pub fn send(&self, action: &str, payload: Value, timeout: Duration) -> Result<Value> {
        let req_id = format!(
            "req-{}-{}",
            self.inner.next.fetch_add(1, Ordering::Relaxed),
            std::process::id()
        );
        let (tx, rx) = channel();
        let (mode, out) = {
            let mut st = lock(&self.inner.state);
            if st.conns.is_empty() {
                return Err(OverteError::NoBridge);
            }
            let wants_interface = INTERFACE_ONLY.contains(&action);
            let pos_missing = action == "find_nearby" && payload.get("position").is_none();
            let pick = |m: &str| st.conns.iter().position(|c| c.mode() == Some(m));
            let idx = if wants_interface {
                pick("interface").ok_or_else(|| {
                    OverteError::NeedsInterface(format!(
                        "{action} works only with the bridge loaded in Interface (headless agents cannot do it)"
                    ))
                })?
            } else if pos_missing && pick("interface").is_some() {
                pick("interface").unwrap_or(0)
            } else {
                pick("agent").or_else(|| pick("interface")).unwrap_or(0)
            };
            let mut cmd = match payload {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            cmd.insert("action".into(), Value::String(action.into()));
            cmd.insert("request_id".into(), Value::String(req_id.clone()));
            st.pending.insert(req_id.clone(), tx);
            let conn = &st.conns[idx];
            (
                conn.mode().map(str::to_string),
                conn.tx.send(Out::Text(Value::Object(cmd).to_string())),
            )
        };
        let reply = match out {
            Ok(()) => rx.recv_timeout(timeout).map_err(|_| {
                OverteError::Bridge(format!(
                    "{action}: no reply within {}s",
                    timeout.as_secs_f32()
                ))
            }),
            Err(_) => Err(OverteError::Bridge(format!(
                "{action}: bridge connection closed"
            ))),
        };
        lock(&self.inner.state).pending.remove(&req_id);
        let mut reply = reply?;
        if reply.get("status").and_then(Value::as_str) != Some("success") {
            let msg = reply
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("bridge reported failure");
            let code = reply
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("bridge_error");
            return Err(OverteError::Bridge(format!("{code}: {msg}")));
        }
        if let (Value::Object(m), Some(mode)) = (&mut reply, mode) {
            m.entry("mode").or_insert(Value::String(mode));
        }
        Ok(reply)
    }

    // -- connection handling ---------------------------------------------------------------

    fn handle(&self, stream: TcpStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let Some(head) = peek_head(&stream) else {
            return;
        };
        let (method, target, headers) = parse_head(&head);
        let path = target.split('?').next().unwrap_or("");
        let is_ws = headers
            .get("upgrade")
            .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
        if is_ws && path == WS_ROUTE {
            if query_param(&target, "token").as_deref() != Some(self.inner.token.as_str()) {
                respond(
                    stream,
                    head.len(),
                    401,
                    "text/plain",
                    "bridge token missing or wrong",
                );
                return;
            }
            self.serve_bridge(stream);
            return;
        }
        match (method.as_str(), path) {
            ("GET", BRIDGE_ROUTE) => {
                let host = headers
                    .get("host")
                    .cloned()
                    .unwrap_or_else(|| format!("127.0.0.1:{}", self.inner.addr.port()));
                let body = self.script_for_host(&host);
                respond(stream, head.len(), 200, "application/javascript", &body);
            }
            ("GET", "/health") => {
                respond(stream, head.len(), 200, "application/json", "{\"ok\":true}")
            }
            _ => respond(stream, head.len(), 404, "text/plain", "not found"),
        }
    }

    fn serve_bridge(&self, stream: TcpStream) {
        let Ok(mut ws) = tungstenite::accept(stream) else {
            return;
        };
        let _ = ws
            .get_mut()
            .set_read_timeout(Some(Duration::from_millis(40)));
        let (tx, rx): (Sender<Out>, Receiver<Out>) = channel();
        let id = self.inner.next.fetch_add(1, Ordering::Relaxed);
        let mut info = Map::new();
        // Lets a caller tell a reconnected bridge from the same connection.
        info.insert(
            "connected_at".into(),
            Value::from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0),
            ),
        );
        lock(&self.inner.state).conns.push(Conn { id, info, tx });
        'conn: loop {
            while let Ok(out) = rx.try_recv() {
                match out {
                    Out::Text(t) => {
                        if ws.send(tungstenite::Message::text(t)).is_err() {
                            break 'conn;
                        }
                    }
                    Out::Close => {
                        let _ = ws.close(None);
                        let _ = ws.flush();
                        break 'conn;
                    }
                }
            }
            match ws.read() {
                Ok(msg) if msg.is_close() => break,
                Ok(msg) => {
                    if let Ok(text) = msg.to_text() {
                        self.incoming(id, text);
                    }
                }
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        lock(&self.inner.state).conns.retain(|c| c.id != id);
    }

    fn incoming(&self, conn_id: u64, text: &str) {
        let Ok(Value::Object(msg)) = serde_json::from_str::<Value>(text) else {
            return;
        };
        let mut st = lock(&self.inner.state);
        if msg.get("type").and_then(Value::as_str) == Some("hello") {
            let mode = msg.get("mode").and_then(Value::as_str).map(str::to_string);
            // A newer bridge of the same mode replaces the older one.
            for c in st.conns.iter().filter(|c| c.id != conn_id) {
                if mode.is_some() && c.mode() == mode.as_deref() {
                    let _ = c.tx.send(Out::Close);
                }
            }
            if let Some(c) = st.conns.iter_mut().find(|c| c.id == conn_id) {
                for (k, v) in &msg {
                    if k != "type" {
                        c.info.insert(k.clone(), v.clone());
                    }
                }
            }
            if mode.is_some() {
                st.conns
                    .retain(|c| c.id == conn_id || c.mode() != mode.as_deref());
            }
            return;
        }
        if let Some(id) = msg.get("request_id").and_then(Value::as_str) {
            if let Some(tx) = st.pending.remove(id) {
                let _ = tx.send(Value::Object(msg));
            }
        }
    }
}

/// Read (without consuming) up to the end of the HTTP request head.
fn peek_head(stream: &TcpStream) -> Option<String> {
    let mut buf = vec![0u8; 8192];
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let n = stream.peek(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        if let Some(pos) = buf[..n].windows(4).position(|w| w == b"\r\n\r\n") {
            return Some(String::from_utf8_lossy(&buf[..pos + 4]).to_string());
        }
        if n == buf.len() || Instant::now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn parse_head(head: &str) -> (String, String, HashMap<String, String>) {
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("").to_string();
    let target = first.next().unwrap_or("").to_string();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    (method, target, headers)
}

fn query_param(target: &str, key: &str) -> Option<String> {
    target
        .split_once('?')?
        .1
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.to_string())
}

fn respond(mut stream: TcpStream, head_len: usize, status: u16, ctype: &str, body: &str) {
    // Consume the request head we only peeked at.
    let mut sink = vec![0u8; head_len];
    let _ = stream.read_exact(&mut sink);
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        _ => "Not Found",
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
}

/// A fresh random token from the OS-seeded hasher keys (not a cryptographic secret: it only
/// keeps stale bridge copies out, see module docs).
pub fn new_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::new();
    for i in 0..2u8 {
        let mut h = RandomState::new().build_hasher();
        h.write_u8(i);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        h.write_u32(std::process::id());
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use tungstenite::{connect, Message};

    fn hub() -> Hub {
        Hub::start((Ipv4Addr::LOCALHOST, 0).into(), "tok123".into()).unwrap()
    }

    type Client = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

    fn bridge(h: &Hub, mode: &str) -> Client {
        let url = format!("ws://{}{WS_ROUTE}?token=tok123", h.addr());
        let (mut ws, _) = connect(url).unwrap();
        ws.send(Message::text(
            json!({ "type": "hello", "mode": mode, "can_rez": true }).to_string(),
        ))
        .unwrap();
        assert!(h.wait_for(Some(mode), Duration::from_secs(5)));
        ws
    }

    /// Answer the next command on `ws` with `fields`, return the command.
    fn answer(ws: &mut Client, fields: Value) -> Value {
        let cmd: Value = serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap();
        let mut reply = fields.as_object().cloned().unwrap_or_default();
        reply.insert("request_id".into(), cmd["request_id"].clone());
        reply.entry("status").or_insert(json!("success"));
        ws.send(Message::text(Value::Object(reply).to_string()))
            .unwrap();
        cmd
    }

    fn http_get(h: &Hub, path: &str) -> String {
        let mut s = TcpStream::connect(h.addr()).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: goliath:14119\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn served_script_points_back_with_token() {
        let h = hub();
        let r = http_get(&h, BRIDGE_ROUTE);
        assert!(r.starts_with("HTTP/1.1 200"));
        assert!(r.contains("ws://goliath:14119/api/overte/ws?token=tok123"));
        assert!(!r.contains(WS_PLACEHOLDER));
        assert!(http_get(&h, "/nope").starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn websocket_without_token_is_refused() {
        let h = hub();
        assert!(connect(format!("ws://{}{WS_ROUTE}", h.addr())).is_err());
        assert!(connect(format!("ws://{}{WS_ROUTE}?token=wrong", h.addr())).is_err());
        assert!(!h.connected());
        assert!(matches!(
            h.send("spawn", json!({}), Duration::from_secs(1)),
            Err(OverteError::NoBridge)
        ));
    }

    #[test]
    fn agent_gets_world_edits_interface_gets_avatar_calls() {
        let h = hub();
        let mut agent = bridge(&h, "agent");
        let mut iface = bridge(&h, "interface");
        assert_eq!(h.status()["bridge"]["mode"], "agent");

        let h2 = h.clone();
        let t = std::thread::spawn(move || {
            h2.send("spawn", json!({ "properties": {} }), Duration::from_secs(5))
        });
        let cmd = answer(&mut agent, json!({ "entity_id": "{a}" }));
        assert_eq!(cmd["action"], "spawn");
        assert_eq!(t.join().unwrap().unwrap()["mode"], "agent");

        let h2 = h.clone();
        let t = std::thread::spawn(move || {
            h2.send(
                "server_script_status",
                json!({ "entity_id": "{e}" }),
                Duration::from_secs(5),
            )
        });
        let cmd = answer(&mut iface, json!({ "is_running": true }));
        assert_eq!(cmd["action"], "server_script_status");
        assert_eq!(t.join().unwrap().unwrap()["mode"], "interface");
    }

    #[test]
    fn interface_only_actions_refused_headless_without_asking_the_agent() {
        let h = hub();
        let mut agent = bridge(&h, "agent");
        let err = h
            .send(
                "server_script_status",
                json!({ "entity_id": "{e}" }),
                Duration::from_secs(1),
            )
            .unwrap_err();
        assert!(matches!(err, OverteError::NeedsInterface(_)));
        // The next thing the agent sees is this delete, not the refused call.
        let h2 = h.clone();
        let t = std::thread::spawn(move || {
            h2.send(
                "delete",
                json!({ "entity_id": "{x}" }),
                Duration::from_secs(5),
            )
        });
        assert_eq!(answer(&mut agent, json!({}))["action"], "delete");
        t.join().unwrap().unwrap();
    }

    #[test]
    fn bridge_failure_is_an_error_and_newer_bridge_replaces_older() {
        let h = hub();
        let mut old = bridge(&h, "agent");
        let h2 = h.clone();
        let t = std::thread::spawn(move || h2.send("spawn", json!({}), Duration::from_secs(5)));
        answer(
            &mut old,
            json!({ "status": "error", "code": "cannot_rez", "message": "no" }),
        );
        let err = t.join().unwrap().unwrap_err().to_string();
        assert!(err.contains("cannot_rez"), "{err}");

        let mut new = bridge(&h, "agent");
        new.send(Message::text(
            json!({ "type": "hello", "mode": "agent", "version": "new" }).to_string(),
        ))
        .unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while h.status()["bridges"]["agent"]["version"] != "new" && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(h.status()["bridges"]["agent"]["version"], "new");
        assert_eq!(h.status()["bridges"].as_object().unwrap().len(), 1);
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(new_token(), new_token());
        assert_eq!(new_token().len(), 32);
    }
}
