//! Synchronous ResoniteLink client: one request at a time, replies matched by
//! `sourceMessageId`. The caller (the XRCraft session) serialises access.

use crate::{ResoniteError, Result};
use serde_json::{Map, Value};
use std::net::TcpStream;
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

pub struct Client {
    ws: Ws,
    port: u16,
    next: u64,
    /// `requestSessionData` reply: resoniteVersion, resoniteLinkVersion, uniqueSessionId.
    pub session: Value,
    pub timeout: Duration,
}

impl Client {
    /// Connect to `localhost:<port>` (the link answers on loopback only) and fetch session data.
    pub fn connect(port: u16) -> Result<Client> {
        Self::connect_host("localhost", port)
    }

    pub fn connect_host(host: &str, port: u16) -> Result<Client> {
        let url = format!("ws://{host}:{port}");
        let (ws, _) = tungstenite::connect(&url).map_err(|e| {
            ResoniteError::Unreachable(format!(
                "{url}: {e}; is ResoniteLink enabled for the session?"
            ))
        })?;
        if let MaybeTlsStream::Plain(s) = ws.get_ref() {
            let _ = s.set_read_timeout(Some(Duration::from_millis(250)));
        }
        let mut c = Client {
            ws,
            port,
            next: 1,
            session: Value::Null,
            timeout: Duration::from_secs(10),
        };
        c.session = c.request("requestSessionData", Map::new())?;
        Ok(c)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Send one message and wait for its reply. `success: false` becomes an error carrying
    /// `errorInfo`.
    pub fn request(&mut self, ty: &str, mut fields: Map<String, Value>) -> Result<Value> {
        let id = format!("xrcraft-{}", self.next);
        self.next += 1;
        fields.insert("$type".into(), Value::String(ty.into()));
        fields.insert("messageId".into(), Value::String(id.clone()));
        self.ws
            .send(Message::text(Value::Object(fields).to_string()))
            .map_err(|e| ResoniteError::Unreachable(format!("send {ty}: {e}")))?;
        let end = Instant::now() + self.timeout;
        loop {
            if Instant::now() >= end {
                return Err(ResoniteError::Timeout(format!(
                    "{ty}: no reply within {}s",
                    self.timeout.as_secs()
                )));
            }
            let msg = match self.ws.read() {
                Ok(m) => m,
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue
                }
                Err(e) => {
                    return Err(ResoniteError::Unreachable(format!(
                        "{ty}: connection lost ({e})"
                    )))
                }
            };
            if msg.is_close() {
                return Err(ResoniteError::Unreachable(format!(
                    "{ty}: Resonite closed the connection"
                )));
            }
            let Ok(text) = msg.to_text() else { continue };
            let Ok(reply) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if reply.get("sourceMessageId").and_then(Value::as_str) != Some(id.as_str()) {
                continue; // unsolicited or someone else's
            }
            if reply.get("success").and_then(Value::as_bool) == Some(false) {
                let info = reply
                    .get("errorInfo")
                    .and_then(Value::as_str)
                    .unwrap_or("ResoniteLink reported failure");
                return Err(ResoniteError::Link(format!("{ty}: {info}")));
            }
            return Ok(reply);
        }
    }
}

#[cfg(any(test, feature = "fake"))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
pub mod fake {
    //! A small fake ResoniteLink server over a real WebSocket, for tests. It keeps slots and
    //! components in memory and answers the message types XRCraft sends.
    use serde_json::{json, Map, Value};
    use std::collections::BTreeMap;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use tungstenite::Message;

    #[derive(Default)]
    pub struct World {
        pub slots: BTreeMap<String, Value>,
        pub components: BTreeMap<String, Value>,
        pub received: Vec<Value>,
        pub next: u64,
        /// Send one unrelated message before every reply (protocol allows unsolicited ones).
        pub chatter: bool,
    }

    pub fn start(world: Arc<Mutex<World>>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let world = world.clone();
                std::thread::spawn(move || {
                    let mut ws = tungstenite::accept(stream).unwrap();
                    while let Ok(msg) = ws.read() {
                        let Ok(text) = msg.to_text() else { break };
                        let Ok(req) = serde_json::from_str::<Value>(text) else {
                            continue;
                        };
                        let (reply, chatter) = {
                            let mut w = world.lock().unwrap();
                            w.received.push(req.clone());
                            (handle(&mut w, &req), w.chatter)
                        };
                        if chatter {
                            let _ = ws.send(Message::text(
                                json!({ "$type": "sessionData", "sourceMessageId": "other" })
                                    .to_string(),
                            ));
                        }
                        if ws.send(Message::text(reply.to_string())).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        port
    }

    fn ok(req: &Value, ty: &str, extra: Value) -> Value {
        let mut m = Map::new();
        m.insert("$type".into(), json!(ty));
        m.insert("sourceMessageId".into(), req["messageId"].clone());
        m.insert("success".into(), json!(true));
        if let Value::Object(e) = extra {
            m.extend(e);
        }
        Value::Object(m)
    }

    fn fail(req: &Value, info: &str) -> Value {
        json!({ "$type": "response", "sourceMessageId": req["messageId"], "success": false, "errorInfo": info })
    }

    fn handle(w: &mut World, req: &Value) -> Value {
        let new_id = |w: &mut World| {
            w.next += 1;
            format!("Reso_{:X}", w.next)
        };
        match req["$type"].as_str().unwrap_or("") {
            "requestSessionData" => ok(
                req,
                "sessionData",
                json!({ "resoniteVersion": "2026.test", "resoniteLinkVersion": "0.13.1.0", "uniqueSessionId": "S-test" }),
            ),
            "addSlot" => {
                let id = new_id(w);
                w.slots.insert(id.clone(), req["data"].clone());
                ok(req, "newEntityId", json!({ "entityId": id }))
            }
            "getSlot" => {
                let id = req["slotId"].as_str().unwrap_or("");
                if req["depth"].as_i64() == Some(-1) {
                    return fail(req, "fake: full-subtree depth refused");
                }
                if id == "Root" {
                    return ok(
                        req,
                        "slotData",
                        json!({ "data": { "id": "Root", "name": { "value": "Root" } } }),
                    );
                }
                match w.slots.get(id) {
                    Some(s) => ok(req, "slotData", json!({ "data": s })),
                    None => fail(req, &format!("slot {id} not found")),
                }
            }
            "updateSlot" => {
                let id = req["data"]["id"].as_str().unwrap_or("").to_string();
                match w.slots.get_mut(&id) {
                    Some(Value::Object(s)) => {
                        if let Value::Object(d) = &req["data"] {
                            for (k, v) in d {
                                s.insert(k.clone(), v.clone());
                            }
                        }
                        ok(req, "response", json!({}))
                    }
                    _ => fail(req, "slot not found"),
                }
            }
            "removeSlot" => match w.slots.remove(req["slotId"].as_str().unwrap_or("")) {
                Some(_) => ok(req, "response", json!({})),
                None => fail(req, "slot not found"),
            },
            "addComponent" => {
                let slot = req["containerSlotId"].as_str().unwrap_or("");
                if !w.slots.contains_key(slot) {
                    return fail(req, "container slot not found");
                }
                let id = new_id(w);
                let mut c = req["data"].clone();
                c["slot"] = json!(slot);
                w.components.insert(id.clone(), c);
                ok(req, "newEntityId", json!({ "entityId": id }))
            }
            "getComponent" => match w.components.get(req["componentId"].as_str().unwrap_or("")) {
                Some(c) => ok(req, "componentData", json!({ "data": c })),
                None => fail(req, "component not found"),
            },
            "updateComponent" => {
                let id = req["data"]["id"].as_str().unwrap_or("").to_string();
                match w.components.get_mut(&id) {
                    Some(c) => {
                        if let (Some(Value::Object(m)), Value::Object(new)) =
                            (c.get_mut("members"), &req["data"]["members"])
                        {
                            for (k, v) in new {
                                m.insert(k.clone(), v.clone());
                            }
                        } else {
                            c["members"] = req["data"]["members"].clone();
                        }
                        ok(req, "response", json!({}))
                    }
                    None => fail(req, "component not found"),
                }
            }
            "removeComponent" => match w
                .components
                .remove(req["componentId"].as_str().unwrap_or(""))
            {
                Some(_) => ok(req, "response", json!({})),
                None => fail(req, "component not found"),
            },
            "importMeshJSON" => ok(
                req,
                "assetData",
                json!({ "assetURL": "local://fake/mesh.meshx" }),
            ),
            "getComponentTypeList" => ok(
                req,
                "componentTypeList",
                json!({ "componentTypes": ["[FrooxEngine]FrooxEngine.BoxMesh"] }),
            ),
            other => fail(req, &format!("unknown message {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{start, World};
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn connect_reads_session_and_replies_are_matched_by_id() {
        let world = Arc::new(Mutex::new(World {
            chatter: true,
            ..Default::default()
        }));
        let port = start(world.clone());
        let mut c = Client::connect_host("127.0.0.1", port).unwrap();
        assert_eq!(c.session["resoniteLinkVersion"], "0.13.1.0");
        let r = c
            .request(
                "addSlot",
                obj(json!({ "data": { "name": { "$type": "string", "value": "A" } } })),
            )
            .unwrap();
        assert!(r["entityId"].as_str().unwrap().starts_with("Reso_"));
        let sent = &world.lock().unwrap().received;
        assert!(sent.iter().all(|m| m["messageId"]
            .as_str()
            .is_some_and(|i| i.starts_with("xrcraft-"))));
    }

    #[test]
    fn failures_carry_error_info_and_dead_ports_are_unreachable() {
        let port = start(Arc::new(Mutex::new(World::default())));
        let mut c = Client::connect_host("127.0.0.1", port).unwrap();
        let err = c
            .request("removeSlot", obj(json!({ "slotId": "nope" })))
            .unwrap_err()
            .to_string();
        assert!(
            err.starts_with("resonite_link_error") && err.contains("not found"),
            "{err}"
        );
        assert!(matches!(
            Client::connect_host("127.0.0.1", 9),
            Err(ResoniteError::Unreachable(_))
        ));
    }
}
