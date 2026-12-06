//! The Overte domain-server admin HTTP API (HTTP Basic).
//!
//! Two settings endpoints exist and they are not interchangeable:
//! `/settings.json` (domain settings: security, permissions, ...) and
//! `/content-settings.json` (content settings: persistent scripts, entity server, ...).
//! A POST of a setting to the wrong one is answered `{"status": "success"}` and dropped, so
//! every write here is read back before it is reported as done.

use crate::{OverteError, Result};
use serde_json::{json, Map, Value};
use std::time::Duration;

pub const SETTINGS: &str = "/settings.json";
pub const CONTENT_SETTINGS: &str = "/content-settings.json";

/// Standard permission ranks every domain has.
pub const STANDARD_RANKS: [&str; 4] = ["anonymous", "friends", "localhost", "logged-in"];

/// Permission flags of a standard rank (domain describe-settings, Overte 2026.x).
pub const PERMISSION_FLAGS: [&str; 11] = [
    "id_can_connect",
    "id_can_rez",
    "id_can_rez_tmp",
    "id_can_rez_avatar_entities",
    "id_can_write_to_asset_server",
    "id_can_adjust_locks",
    "id_can_kick",
    "id_can_replace_content",
    "id_can_connect_past_max_capacity",
    "id_can_get_and_set_private_user_data",
    "id_can_view_asset_urls",
];

/// Client for one domain-server's admin API.
pub struct DomainAdmin {
    base: String,
    auth: String,
    agent: ureq::Agent,
    /// Pause between read-back attempts (the domain may restart to apply a change).
    pub verify_interval: Duration,
    /// Read-back attempts before a write counts as not applied.
    pub verify_attempts: u32,
}

impl DomainAdmin {
    pub fn new(base: &str, user: &str, password: &str) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            base: base.trim_end_matches('/').to_string(),
            auth: format!("Basic {}", base64(format!("{user}:{password}").as_bytes())),
            agent,
            verify_interval: Duration::from_secs(1),
            verify_attempts: 15,
        }
    }

    /// From OVERTE_DOMAIN_HOST / OVERTE_DOMAIN_ADMIN_PORT / OVERTE_ADMIN_USER /
    /// OVERTE_ADMIN_PASSWORD, defaulting to localhost:40100 and the fleet's admin/admin.
    pub fn from_env() -> Self {
        let var = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
        let base = format!(
            "http://{}:{}",
            var("OVERTE_DOMAIN_HOST", "localhost"),
            var("OVERTE_DOMAIN_ADMIN_PORT", "40100")
        );
        Self::new(
            &base,
            &var("OVERTE_ADMIN_USER", "admin"),
            &var("OVERTE_ADMIN_PASSWORD", "admin"),
        )
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    fn finish(
        &self,
        what: &str,
        res: std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<String> {
        let mut resp = res.map_err(|e| OverteError::Unreachable(format!("{} ({e})", self.base)))?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| OverteError::Http(format!("{what}: {e}")))?;
        match status {
            401 => Err(OverteError::Auth),
            s if s >= 400 => Err(OverteError::Http(format!(
                "{what}: HTTP {s}: {}",
                text.chars().take(300).collect::<String>()
            ))),
            _ => Ok(text),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    pub fn get_json(&self, path: &str) -> Result<Value> {
        let res = self
            .agent
            .get(&self.url(path))
            .header("Authorization", &self.auth)
            .call();
        let text = self.finish(&format!("GET {path}"), res)?;
        serde_json::from_str(&text)
            .map_err(|e| OverteError::Http(format!("GET {path}: not JSON: {e}")))
    }

    fn post_body(&self, path: &str, content_type: &str, body: String) -> Result<String> {
        let res = self
            .agent
            .post(&self.url(path))
            .header("Authorization", &self.auth)
            .header("Content-Type", content_type)
            .send(body);
        self.finish(&format!("POST {path}"), res)
    }

    fn post_empty(&self, path: &str) -> Result<String> {
        let res = self
            .agent
            .post(&self.url(path))
            .header("Authorization", &self.auth)
            .send_empty();
        self.finish(&format!("POST {path}"), res)
    }

    fn delete(&self, path: &str) -> Result<String> {
        let res = self
            .agent
            .delete(&self.url(path))
            .header("Authorization", &self.auth)
            .call();
        self.finish(&format!("DELETE {path}"), res)
    }

    /// The `values` part of a settings document.
    pub fn values(&self, path: &str) -> Result<Value> {
        let doc = self.get_json(path)?;
        Ok(match doc.get("values") {
            Some(v) => v.clone(),
            None => doc,
        })
    }

    /// POST a settings fragment, then poll until `applied(values)` holds.
    pub fn write_and_verify(
        &self,
        path: &str,
        body: &Value,
        applied: impl Fn(&Value) -> bool,
        what: &str,
    ) -> Result<()> {
        self.post_body(path, "application/json", body.to_string())?;
        let mut last = String::new();
        for _ in 0..self.verify_attempts.max(1) {
            match self.values(path) {
                Ok(v) if applied(&v) => return Ok(()),
                Ok(_) => last = "value differs".into(),
                // The domain-server may be restarting to apply the change.
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(self.verify_interval);
        }
        Err(OverteError::NotApplied(format!(
            "the domain-server accepted the {what} write but it did not read back ({last})"
        )))
    }

    /// Connected nodes (`/nodes.json`).
    pub fn nodes(&self) -> Result<Value> {
        let doc = self.get_json("/nodes.json")?;
        Ok(doc.get("nodes").cloned().unwrap_or(doc))
    }

    /// The persistent-script table (content setting). An empty table reads as `""`.
    pub fn persistent_scripts(&self) -> Result<Vec<Value>> {
        Ok(script_rows(&self.values(CONTENT_SETTINGS)?))
    }

    /// Register `url` as a persistent script (idempotent). Returns whether it changed.
    pub fn install_persistent_script(&self, url: &str) -> Result<bool> {
        let mut rows = self.persistent_scripts()?;
        if rows
            .iter()
            .any(|r| r.get("url").and_then(Value::as_str) == Some(url))
        {
            return Ok(false);
        }
        rows.push(json!({ "url": url, "num_instances": 1, "pool": "" }));
        let mut wanted: Vec<String> = rows.iter().map(row_url).collect();
        wanted.sort();
        self.write_and_verify(
            CONTENT_SETTINGS,
            &json!({ "scripts": { "persistent_scripts": rows } }),
            |v| {
                let mut got: Vec<String> = script_rows(v).iter().map(row_url).collect();
                got.sort();
                got == wanted
            },
            "persistent script",
        )?;
        Ok(true)
    }

    /// Remove `url` from the persistent scripts (idempotent). Returns whether it changed.
    pub fn uninstall_persistent_script(&self, url: &str) -> Result<bool> {
        let rows = self.persistent_scripts()?;
        let kept: Vec<Value> = rows
            .iter()
            .filter(|r| r.get("url").and_then(Value::as_str) != Some(url))
            .cloned()
            .collect();
        if kept.len() == rows.len() {
            return Ok(false);
        }
        let mut wanted: Vec<String> = kept.iter().map(row_url).collect();
        wanted.sort();
        self.write_and_verify(
            CONTENT_SETTINGS,
            &json!({ "scripts": { "persistent_scripts": kept } }),
            |v| {
                let mut got: Vec<String> = script_rows(v).iter().map(row_url).collect();
                got.sort();
                got == wanted
            },
            "persistent script removal",
        )?;
        Ok(true)
    }

    /// The domain's own content archives, newest first.
    pub fn backups(&self) -> Result<Value> {
        let mut doc = self.get_json("/api/backups")?;
        if let Some(Value::Array(list)) = doc.get_mut("backups") {
            list.sort_by_key(|b| {
                std::cmp::Reverse(
                    b.get("createdAtMillis")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                )
            });
        }
        Ok(doc)
    }

    /// Take a manual backup now and return its listing entry.
    pub fn backup_create(&self, name: &str) -> Result<Value> {
        if name.is_empty()
            || name.len() > 64
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(OverteError::Invalid(
                "backup name: 1-64 letters, digits, - or _".into(),
            ));
        }
        self.post_body(
            "/api/backups",
            "application/x-www-form-urlencoded",
            format!("name={name}"),
        )?;
        let doc = self.backups()?;
        doc.get("backups")
            .and_then(Value::as_array)
            .and_then(|list| {
                list.iter().find(|b| {
                    b.get("isManualBackup").and_then(Value::as_bool) == Some(true)
                        && b.get("name").and_then(Value::as_str) == Some(name)
                })
            })
            .cloned()
            .ok_or_else(|| {
                OverteError::NotApplied(
                    "the domain-server accepted the backup but does not list it".into(),
                )
            })
    }

    /// Replace the domain's content with a backup. `confirm` must be true.
    ///
    /// Confirmed by reading back `installed_content`: the domain-server often drops the
    /// connection while answering the recover call (seen live on 2026.10.1; the restore still
    /// happened), so the reply proves nothing either way. Returns `installed_content`.
    pub fn backup_restore(&self, id: &str, confirm: bool) -> Result<Value> {
        check_backup_id(id)?;
        if !confirm {
            return Err(OverteError::Invalid(
                "confirm_required: restoring replaces the domain's current content; pass confirm=true".into(),
            ));
        }
        let installed_at = |doc: &Value| {
            doc.pointer("/installed_content/install_time")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        };
        let before = installed_at(&self.backups()?);
        match self.post_empty(&format!("/api/backups/recover/{id}")) {
            Ok(_) | Err(OverteError::Unreachable(_)) => {}
            Err(e) => return Err(e),
        }
        let mut last = String::from("no answer");
        for _ in 0..self.verify_attempts.max(1) * 2 {
            match self.backups() {
                Ok(doc) => {
                    let file = doc
                        .pointer("/installed_content/filename")
                        .and_then(Value::as_str);
                    if file == Some(id) && installed_at(&doc) > before {
                        return Ok(doc.get("installed_content").cloned().unwrap_or(Value::Null));
                    }
                    last = format!("installed content is {}", file.unwrap_or("(none)"));
                }
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(self.verify_interval);
        }
        Err(OverteError::NotApplied(format!(
            "restore of {id} was sent but did not show as installed ({last})"
        )))
    }

    pub fn backup_delete(&self, id: &str) -> Result<()> {
        check_backup_id(id)?;
        self.delete(&format!("/api/backups/{id}"))?;
        Ok(())
    }

    /// Standard-rank permissions as `{rank: {flag: bool}}`.
    pub fn permissions(&self) -> Result<Value> {
        let rows = permission_rows(&self.values(SETTINGS)?);
        let mut out = Map::new();
        for r in rows {
            if let Some(rank) = r.get("permissions_id").and_then(Value::as_str) {
                let flags: Map<String, Value> = PERMISSION_FLAGS
                    .iter()
                    .map(|f| {
                        (
                            f.to_string(),
                            Value::Bool(r.get(*f).and_then(Value::as_bool).unwrap_or(false)),
                        )
                    })
                    .collect();
                out.insert(rank.to_string(), Value::Object(flags));
            }
        }
        Ok(Value::Object(out))
    }

    /// Change some flags of one standard rank; others stay. Returns `{before, after}`.
    pub fn permissions_set(&self, rank: &str, changes: &Map<String, Value>) -> Result<Value> {
        if !STANDARD_RANKS.contains(&rank) {
            return Err(OverteError::Invalid(format!(
                "rank must be one of {STANDARD_RANKS:?}"
            )));
        }
        let mut wanted: Vec<(String, bool)> = Vec::new();
        for (k, v) in changes {
            if !PERMISSION_FLAGS.contains(&k.as_str()) {
                return Err(OverteError::Invalid(format!(
                    "unknown permission flag: {k}"
                )));
            }
            let b = v
                .as_bool()
                .ok_or_else(|| OverteError::Invalid(format!("{k} must be true or false")))?;
            wanted.push((k.clone(), b));
        }
        if wanted.is_empty() {
            return Err(OverteError::Invalid("no permission flags given".into()));
        }
        let mut rows = permission_rows(&self.values(SETTINGS)?);
        let idx = match rows
            .iter()
            .position(|r| r.get("permissions_id").and_then(Value::as_str) == Some(rank))
        {
            Some(i) => i,
            None => {
                rows.push(json!({ "permissions_id": rank }));
                rows.len() - 1
            }
        };
        let mut before = Map::new();
        if let Some(Value::Object(row)) = rows.get_mut(idx) {
            for (k, b) in &wanted {
                before.insert(
                    k.clone(),
                    Value::Bool(row.get(k).and_then(Value::as_bool).unwrap_or(false)),
                );
                row.insert(k.clone(), Value::Bool(*b));
            }
        }
        self.write_and_verify(
            SETTINGS,
            &json!({ "security": { "standard_permissions": rows } }),
            |v| {
                permission_rows(v)
                    .iter()
                    .find(|r| r.get("permissions_id").and_then(Value::as_str) == Some(rank))
                    .is_some_and(|r| {
                        wanted
                            .iter()
                            .all(|(k, b)| r.get(k).and_then(Value::as_bool).unwrap_or(false) == *b)
                    })
            },
            "permissions",
        )?;
        let after: Map<String, Value> = wanted
            .into_iter()
            .map(|(k, b)| (k, Value::Bool(b)))
            .collect();
        Ok(json!({ "rank": rank, "before": before, "after": after }))
    }
}

fn row_url(r: &Value) -> String {
    r.get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn script_rows(values: &Value) -> Vec<Value> {
    match values.pointer("/scripts/persistent_scripts") {
        Some(Value::Array(rows)) => rows.iter().filter(|r| r.is_object()).cloned().collect(),
        _ => Vec::new(),
    }
}

fn permission_rows(values: &Value) -> Vec<Value> {
    match values.pointer("/security/standard_permissions") {
        Some(Value::Array(rows)) => rows.iter().filter(|r| r.is_object()).cloned().collect(),
        _ => Vec::new(),
    }
}

fn check_backup_id(id: &str) -> Result<()> {
    let ok = id.ends_with(".zip")
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(OverteError::Invalid(format!("invalid backup id: {id}")))
    }
}

/// Standard base64 (RFC 4648) for the Basic auth header.
pub fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod fake {
    //! A minimal fake domain-server admin API over real HTTP, for tests.
    use serde_json::{json, Value};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    pub struct State {
        pub content: Value,
        pub settings: Value,
        pub backups: Vec<Value>,
        pub drop_writes: bool,
        /// Like the real domain-server: apply the recover, then drop the connection unanswered.
        pub drop_recover_reply: bool,
        /// Answer the recover call but install nothing.
        pub ignore_recover: bool,
        pub installed: Value,
        pub calls: Vec<(String, String)>,
    }

    pub fn start(state: Arc<Mutex<State>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = state.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut parts = line.split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let path = parts.next().unwrap_or("").to_string();
                    let mut len = 0usize;
                    let mut authed = false;
                    loop {
                        let mut h = String::new();
                        reader.read_line(&mut h).unwrap();
                        let t = h.trim_end();
                        if t.is_empty() {
                            break;
                        }
                        let lower = t.to_ascii_lowercase();
                        if let Some(v) = lower.strip_prefix("content-length:") {
                            len = v.trim().parse().unwrap_or(0);
                        }
                        if lower.starts_with("authorization: basic ") {
                            authed = t.ends_with(&super::base64(b"admin:admin"));
                        }
                    }
                    let mut body = vec![0u8; len];
                    reader.read_exact(&mut body).unwrap();
                    let body = String::from_utf8_lossy(&body).to_string();
                    let (status, reply) = if authed || path.starts_with("/public/") {
                        route(&state, &method, &path, &body)
                    } else {
                        (401, json!({ "error": "unauthorized" }))
                    };
                    if status == 0 {
                        return; // drop the connection without a reply
                    }
                    let text = reply.to_string();
                    let mut s = stream;
                    let _ = write!(
                        s,
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    );
                });
            }
        });
        format!("http://{addr}")
    }

    fn route(state: &Arc<Mutex<State>>, method: &str, path: &str, body: &str) -> (u16, Value) {
        let mut s = state.lock().unwrap();
        s.calls.push((method.to_string(), path.to_string()));
        match (method, path) {
            ("GET", "/content-settings.json") => (200, json!({ "values": s.content })),
            ("GET", "/settings.json") => (200, json!({ "values": s.settings })),
            ("POST", "/content-settings.json") | ("POST", "/settings.json") => {
                if !s.drop_writes {
                    let v: Value = serde_json::from_str(body).unwrap();
                    let target = if path.starts_with("/content") {
                        &mut s.content
                    } else {
                        &mut s.settings
                    };
                    if let (Value::Object(t), Value::Object(src)) = (target, v) {
                        for (k, v) in src {
                            t.insert(k, v);
                        }
                    }
                }
                (200, json!({ "status": "success" }))
            }
            ("GET", "/api/backups") => (
                200,
                json!({ "backups": s.backups, "status": {}, "installed_content": s.installed }),
            ),
            ("POST", p) if p.starts_with("/api/backups/recover/") => {
                if !s.ignore_recover {
                    let id = p.trim_start_matches("/api/backups/recover/").to_string();
                    let t = s
                        .installed
                        .get("install_time")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        + 1;
                    s.installed = json!({ "filename": id, "install_time": t });
                }
                if s.drop_recover_reply {
                    (0, Value::Null)
                } else {
                    (200, json!({ "success": true }))
                }
            }
            ("POST", "/api/backups") => {
                let name = body.trim_start_matches("name=").to_string();
                let n = s.backups.len() as i64 + 10;
                s.backups.push(json!({ "id": format!("backup-{name}-x.zip"), "name": name, "isManualBackup": true, "createdAtMillis": n }));
                (200, json!({ "success": true }))
            }
            ("GET", "/nodes.json") => (200, json!({ "nodes": [{ "type": "entity-server" }] })),
            ("GET", "/public/scene.json") => (
                200,
                json!({ "Entities": [{ "id": "a", "type": "Box" }, { "id": "b", "parentID": "a", "type": "Sphere" }] }),
            ),
            _ if method == "DELETE" && path.starts_with("/api/backups/") => {
                (200, json!({ "success": true }))
            }
            _ => (404, json!({ "error": "not found" })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{start, State};
    use super::*;
    use std::sync::{Arc, Mutex};

    fn admin(state: &Arc<Mutex<State>>) -> DomainAdmin {
        let mut a = DomainAdmin::new(&start(state.clone()), "admin", "admin");
        a.verify_interval = Duration::from_millis(1);
        a.verify_attempts = 3;
        a
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"admin:admin"), "YWRtaW46YWRtaW4=");
    }

    #[test]
    fn install_uses_content_settings_and_is_idempotent() {
        let state = Arc::new(Mutex::new(State {
            content: json!({ "scripts": { "persistent_scripts": "" } }),
            ..Default::default()
        }));
        let a = admin(&state);
        assert!(a.install_persistent_script("http://h/b.js").unwrap());
        assert!(!a.install_persistent_script("http://h/b.js").unwrap());
        assert!(a.install_persistent_script("http://h/other.js").unwrap());
        assert!(a.uninstall_persistent_script("http://h/b.js").unwrap());
        assert!(!a.uninstall_persistent_script("http://h/b.js").unwrap());
        let left: Vec<String> = a
            .persistent_scripts()
            .unwrap()
            .iter()
            .map(row_url)
            .collect();
        assert_eq!(left, vec!["http://h/other.js"]);
        let s = state.lock().unwrap();
        assert!(s
            .calls
            .iter()
            .all(|(m, p)| !(m == "POST" && p == "/settings.json")));
    }

    #[test]
    fn dropped_write_is_reported_not_applied() {
        let state = Arc::new(Mutex::new(State {
            content: json!({ "scripts": { "persistent_scripts": "" } }),
            drop_writes: true,
            ..Default::default()
        }));
        let err = admin(&state)
            .install_persistent_script("http://h/b.js")
            .unwrap_err();
        assert!(matches!(err, OverteError::NotApplied(_)), "{err}");
    }

    #[test]
    fn permissions_set_changes_only_named_flags_of_one_rank() {
        let state = Arc::new(Mutex::new(State {
            settings: json!({ "security": { "standard_permissions": [
                { "permissions_id": "localhost", "id_can_connect": false, "id_can_rez": true },
                { "permissions_id": "anonymous", "id_can_connect": false }
            ] } }),
            ..Default::default()
        }));
        let a = admin(&state);
        let mut ch = Map::new();
        ch.insert("id_can_connect".into(), json!(true));
        let r = a.permissions_set("localhost", &ch).unwrap();
        assert_eq!(r["before"]["id_can_connect"], false);
        let p = a.permissions().unwrap();
        assert_eq!(p["localhost"]["id_can_connect"], true);
        assert_eq!(p["localhost"]["id_can_rez"], true);
        assert_eq!(p["anonymous"]["id_can_connect"], false);
        assert!(a.permissions_set("admins", &ch).is_err());
        let mut bad = Map::new();
        bad.insert("id_can_fly".into(), json!(true));
        assert!(a.permissions_set("localhost", &bad).is_err());
    }

    #[test]
    fn backups_create_restore_delete_with_guards() {
        let state = Arc::new(Mutex::new(State {
            backups: vec![
                json!({ "id": "autobackup-daily-1.zip", "name": "daily", "isManualBackup": false, "createdAtMillis": 1 }),
            ],
            ..Default::default()
        }));
        let a = admin(&state);
        let b = a.backup_create("before-edit").unwrap();
        let id = b["id"].as_str().unwrap().to_string();
        assert_eq!(a.backups().unwrap()["backups"][0]["id"], id.as_str());
        assert!(a.backup_restore(&id, false).is_err());
        assert_eq!(
            a.backup_restore(&id, true).unwrap()["filename"],
            id.as_str()
        );
        a.backup_delete(&id).unwrap();
        assert!(a.backup_create("bad name!").is_err());
        assert!(a.backup_restore("../etc.zip", true).is_err());
        let calls = &state.lock().unwrap().calls;
        assert!(calls.contains(&("POST".into(), format!("/api/backups/recover/{id}"))));
    }

    #[test]
    fn restore_is_judged_by_installed_content_not_by_the_reply() {
        // Real domain-server behaviour: applies the restore, drops the connection unanswered.
        let state = Arc::new(Mutex::new(State {
            drop_recover_reply: true,
            ..Default::default()
        }));
        let a = admin(&state);
        let got = a.backup_restore("backup-a-1.zip", true).unwrap();
        assert_eq!(got["filename"], "backup-a-1.zip");
        // Answered "success" but nothing installed: not applied.
        let state = Arc::new(Mutex::new(State {
            ignore_recover: true,
            ..Default::default()
        }));
        let err = admin(&state)
            .backup_restore("backup-a-1.zip", true)
            .unwrap_err();
        assert!(matches!(err, OverteError::NotApplied(_)), "{err}");
    }

    #[test]
    fn wrong_credentials_and_unreachable_are_distinct_errors() {
        let state = Arc::new(Mutex::new(State::default()));
        let wrong = DomainAdmin::new(&start(state), "admin", "nope");
        assert!(matches!(wrong.nodes(), Err(OverteError::Auth)));
        let gone = DomainAdmin::new("http://127.0.0.1:9", "admin", "admin");
        assert!(matches!(gone.nodes(), Err(OverteError::Unreachable(_))));
    }
}
