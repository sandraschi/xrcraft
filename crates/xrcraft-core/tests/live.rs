//! Live check against a real Overte domain on this machine (`just live`).
//!
//! Needs a domain-server (admin API on 40100, admin/admin unless OVERTE_ADMIN_* say otherwise)
//! and an assignment-client (`assignment-client -n 9`) running. Registers XRCraft's bridge,
//! waits for the headless agent, exercises the commands, and removes what it created,
//! including its own bridge registration. Ignored by `cargo test`; run with --ignored.

use serde_json::{json, Value};
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use xrcraft_core::{Config, Session};

struct Run {
    s: Session,
    checks: Vec<(String, bool, String)>,
}

impl Run {
    fn exec(&mut self, id: &str, args: Value) -> Result<Value, String> {
        self.s.execute(id, &args).map_err(|e| e.to_string())
    }
    fn check(&mut self, name: &str, ok: bool, detail: impl ToString) -> bool {
        let detail: String = detail.to_string().chars().take(220).collect();
        println!("[{}] {name} :: {detail}", if ok { "PASS" } else { "FAIL" });
        self.checks.push((name.into(), ok, detail));
        ok
    }
    fn wait_agent(&self, secs: u64) -> bool {
        self.s
            .hub()
            .is_some_and(|h| h.wait_for(Some("agent"), Duration::from_secs(secs)))
    }
    /// After a domain restart: wait for the agent to drop (briefly) and come back.
    fn wait_agent_back(&self, secs: u64) -> bool {
        let end = Instant::now() + Duration::from_secs(15);
        while self.s.hub().is_some_and(|h| h.has("agent")) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(300));
        }
        self.wait_agent(secs)
    }
    fn until<T>(&mut self, secs: u64, mut f: impl FnMut(&mut Self) -> Option<T>) -> Option<T> {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            if let Some(v) = f(self) {
                return Some(v);
            }
            if Instant::now() >= end {
                return None;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

#[test]
#[ignore = "needs a running Overte domain-server and assignment-client"]
fn live_overte_domain() {
    let port: u16 = std::env::var("XRCRAFT_LIVE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(14119);
    let mut r = Run {
        s: Session::new(Config {
            bridge_bind: Some(SocketAddr::from(([127, 0, 0, 1], port))),
            token: xrcraft_core::load_or_create_token(&xrcraft_core::data_dir()),
            bridge_timeout: Duration::from_secs(15),
            ..Default::default()
        }),
        checks: Vec::new(),
    };
    let tag = format!("xrcraft-live-{}", std::process::id());

    let st = r.exec("overte.domain_status", json!({}));
    if !r.check("domain reachable", st.is_ok(), format!("{st:?}")) {
        panic!("no domain-server");
    }
    let inst = r.exec("overte.bridge_install", json!({}));
    r.check(
        "bridge registered (read back)",
        inst.is_ok(),
        format!("{inst:?}"),
    );
    let agent = r.wait_agent(180);
    let bs = r
        .exec("overte.bridge_status", json!({}))
        .unwrap_or_default();
    if !r.check("headless agent bridge connected", agent, &bs) {
        panic!("agent never connected");
    }
    r.check(
        "agent may create entities",
        bs["bridges"]["agent"]["can_rez"] == true,
        &bs["bridges"],
    );

    // Zone
    let z = r.exec("overte.zone_spawn", json!({ "name": format!("{tag}-zone"), "position": [0, 0, 0], "dimensions": [20, 20, 20], "skybox_color": [0.2, 0.3, 0.8] }));
    let zid = z
        .as_ref()
        .ok()
        .and_then(|v| v["entity_id"].as_str().map(str::to_string));
    r.check("zone spawn", zid.is_some(), format!("{z:?}"));
    if let Some(zid) = &zid {
        let p = r.exec(
            "overte.entity_get",
            json!({ "entity_id": zid, "properties": ["type", "skybox", "skyboxMode"] }),
        );
        let ok = p.as_ref().is_ok_and(|v| {
            v["properties"]["type"] == "Zone"
                && v["properties"]["skybox"]["color"]["blue"]
                    .as_u64()
                    .is_some_and(|b| b > 150)
        });
        r.check("zone reads back with its sky color", ok, format!("{p:?}"));
    }

    // Scene import, parent + child
    let scene = json!([
        { "id": "p", "type": "Box", "name": "table", "position": { "x": 6, "y": 0.5, "z": 6 }, "dimensions": { "x": 1, "y": 0.1, "z": 1 } },
        { "id": "c", "parentID": "p", "type": "Sphere", "name": "ball", "localPosition": { "x": 0, "y": 0.3, "z": 0 }, "dimensions": { "x": 0.2, "y": 0.2, "z": 0.2 } }
    ]);
    let imp = r.exec(
        "overte.scene_import",
        json!({ "entities": scene, "name_prefix": format!("{tag}-") }),
    );
    let created: Vec<(String, String)> = imp
        .as_ref()
        .ok()
        .and_then(|v| v["entities"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|e| {
            (
                e["name"].as_str().unwrap_or("").to_string(),
                e["entity_id"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    r.check(
        "scene import created 2",
        created.len() == 2,
        format!("{imp:?}"),
    );
    let id_of = |n: &str| {
        created
            .iter()
            .find(|(name, _)| name.ends_with(n))
            .map(|(_, id)| id.clone())
    };
    if let (Some(table), Some(ball)) = (id_of("-table"), id_of("-ball")) {
        let p = r.exec(
            "overte.entity_get",
            json!({ "entity_id": ball, "properties": ["parentID", "position"] }),
        );
        let v = p.unwrap_or_default();
        r.check(
            "child parented to imported parent",
            v["properties"]["parentID"] == table.as_str(),
            &v,
        );
        let y = v["properties"]["position"]["y"].as_f64().unwrap_or(0.0);
        r.check(
            "child sits on parent (world y ~0.8)",
            (y - 0.8).abs() < 0.05,
            y,
        );
    }

    // Filtered nearby
    let n = r.exec(
        "overte.nearby",
        json!({ "position": [6, 0.5, 6], "radius": 3, "entity_type": "Sphere" }),
    );
    let items = n
        .as_ref()
        .ok()
        .and_then(|v| v["items"].as_array().cloned())
        .unwrap_or_default();
    r.check(
        "nearby type filter",
        !items.is_empty() && items.iter().all(|i| i["type"] == "Sphere"),
        items.len(),
    );
    let n = r.exec(
        "overte.nearby",
        json!({ "position": [6, 0.5, 6], "radius": 3, "name_contains": format!("{tag}-TABLE") }),
    );
    let names: Vec<Value> = n
        .as_ref()
        .ok()
        .and_then(|v| v["items"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|i| i["name"].clone())
        .collect();
    r.check(
        "nearby name filter (case-insensitive)",
        names == vec![json!(format!("{tag}-table"))],
        format!("{names:?}"),
    );

    // Server-script status is refused headless and the agent survives
    let before = r
        .exec("overte.bridge_status", json!({}))
        .unwrap_or_default()["bridges"]["agent"]["connected_at"]
        .clone();
    let ss = r.exec(
        "overte.script_status",
        json!({ "entity_id": id_of("-table").unwrap_or_default() }),
    );
    r.check(
        "script status refused headless",
        ss.as_ref()
            .is_err_and(|e| e.starts_with("needs_interface_bridge")),
        format!("{ss:?}"),
    );
    std::thread::sleep(Duration::from_secs(3));
    let after = r
        .exec("overte.bridge_status", json!({}))
        .unwrap_or_default()["bridges"]["agent"]["connected_at"]
        .clone();
    r.check(
        "agent still the same connection",
        before == after && !before.is_null(),
        format!("{before} / {after}"),
    );

    // Permissions: flip a harmless flag on localhost and put it back
    let perms = r.exec("overte.permissions", json!({})).unwrap_or_default();
    let orig = perms["standard"]["localhost"]["id_can_view_asset_urls"].as_bool();
    r.check(
        "permissions read",
        orig.is_some(),
        &perms["standard"]["localhost"],
    );
    if let Some(orig) = orig {
        let a = r.exec(
            "overte.permissions_set",
            json!({ "rank": "localhost", "permissions": { "id_can_view_asset_urls": !orig } }),
        );
        r.check("permission change reads back", a.is_ok(), format!("{a:?}"));
        let b = r.exec(
            "overte.permissions_set",
            json!({ "rank": "localhost", "permissions": { "id_can_view_asset_urls": orig } }),
        );
        r.check("permission restored", b.is_ok(), format!("{b:?}"));
        let back = r.wait_agent_back(180);
        r.check("agent back after settings change", back, "");
    }

    // Backup, marker, restore: the marker must be gone afterwards
    let b = r.exec(
        "overte.content_backup_create",
        json!({ "name": format!("xrlive{}", std::process::id()) }),
    );
    let bid = b
        .as_ref()
        .ok()
        .and_then(|v| v["backup"]["id"].as_str().map(str::to_string));
    r.check("content backup created", bid.is_some(), format!("{b:?}"));
    if let Some(bid) = bid {
        r.until(30, |r| {
            let list = r.exec("overte.content_backups", json!({})).ok()?;
            list["backups"]
                .as_array()?
                .iter()
                .any(|x| x["id"] == bid.as_str() && x["isAvailable"] == true)
                .then_some(())
        });
        let m = r.exec(
            "overte.entity_spawn",
            json!({ "type": "Box", "name": format!("{tag}-marker"), "position": [-6, 1, 6] }),
        );
        let mid = m
            .as_ref()
            .ok()
            .and_then(|v| v["entity_id"].as_str().map(str::to_string))
            .unwrap_or_default();
        r.check(
            "marker spawned after backup",
            !mid.is_empty(),
            format!("{m:?}"),
        );
        let refused = r.exec(
            "overte.content_backup_restore",
            json!({ "backup_id": bid, "confirm": false }),
        );
        r.check(
            "restore refuses without confirm",
            refused.is_err(),
            format!("{refused:?}"),
        );
        let rs = r.exec(
            "overte.content_backup_restore",
            json!({ "backup_id": bid, "confirm": true }),
        );
        r.check("restore started", rs.is_ok(), format!("{rs:?}"));
        // Only "not found" from a connected bridge counts.
        let gone = r.until(150, |r| {
            if !r.wait_agent(60) {
                return None;
            }
            match r.exec("overte.entity_get", json!({ "entity_id": mid })) {
                Err(e) if e.contains("not_found") => Some(e),
                _ => None,
            }
        });
        r.check(
            "restore removed the marker",
            gone.is_some(),
            format!("{gone:?}"),
        );
        let d = r.exec("overte.content_backup_delete", json!({ "backup_id": bid }));
        r.check("backup deleted", d.is_ok(), format!("{d:?}"));
    }

    // Clean up (some may already be gone after the restore) and unregister our bridge
    for id in zid.into_iter().chain(created.into_iter().map(|(_, id)| id)) {
        let _ = r.exec("overte.entity_delete", json!({ "entity_id": id }));
    }
    let un = r.exec("overte.bridge_uninstall", json!({}));
    r.check(
        "bridge unregistered (read back)",
        un.as_ref().is_ok_and(|v| v["changed"] == true),
        format!("{un:?}"),
    );

    let failed: Vec<&String> = r.checks.iter().filter(|c| !c.1).map(|c| &c.0).collect();
    println!(
        "\n{}/{} checks passed",
        r.checks.len() - failed.len(),
        r.checks.len()
    );
    assert!(failed.is_empty(), "failed: {failed:?}");
}
