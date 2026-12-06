//! Live check against a real Resonite session on this machine (`just live-resonite`).
//!
//! Needs the Resonite desktop client hosting a world with ResoniteLink enabled
//! (Session settings). Set XRCRAFT_RESONITE_PORT to the link port, or leave it unset to
//! find the session by its UDP announce. Every slot it creates is removed at the end.
//! Ignored by `cargo test`; run with --ignored.

use serde_json::{json, Value};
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
        let detail: String = detail.to_string().chars().take(260).collect();
        println!("[{}] {name} :: {detail}", if ok { "PASS" } else { "FAIL" });
        self.checks.push((name.into(), ok, detail));
        ok
    }
}

fn id_of(v: &Result<Value, String>, key: &str) -> Option<String> {
    v.as_ref()
        .ok()
        .and_then(|v| v[key].as_str().map(str::to_string))
}

#[test]
#[ignore = "needs Resonite hosting a world with ResoniteLink enabled"]
fn live_resonite_session() {
    let mut r = Run {
        s: Session::new(Config::default()),
        checks: Vec::new(),
    };
    let tag = format!("xrcraft-live-{}", std::process::id());
    let connect_args = match std::env::var("XRCRAFT_RESONITE_PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok())
    {
        Some(p) => json!({ "port": p }),
        None => json!({}),
    };
    let c = r.exec("resonite.connect", connect_args);
    if !r.check("connected", c.is_ok(), format!("{c:?}")) {
        panic!("no ResoniteLink session");
    }

    let root = r.exec("resonite.slot_get", json!({ "depth": 1 }));
    r.check(
        "world root readable",
        root.as_ref().is_ok_and(|v| v["slot"]["id"].is_string()),
        format!("{:?}", root.as_ref().map(|v| &v["slot"]["name"])),
    );

    let mut made: Vec<String> = Vec::new();

    // Box: the Size member must exist on BoxMesh and read back.
    let b = r.exec(
        "resonite.shape_spawn",
        json!({ "shape": "box", "name": format!("{tag}-box"), "size": [0.3, 0.4, 0.5], "position": [0, 1, 2], "color": [1, 0.5, 0] }),
    );
    if let Some(s) = id_of(&b, "slot_id") {
        made.push(s);
    }
    r.check("box spawned", b.is_ok(), format!("{b:?}"));
    if let Some(mesh) = id_of(&b, "mesh_id") {
        let g = r.exec("resonite.component_get", json!({ "component_id": mesh }));
        let size = g
            .as_ref()
            .map(|v| v["component"]["members"]["Size"]["value"].clone())
            .unwrap_or_default();
        r.check(
            "BoxMesh.Size reads back",
            (size["y"].as_f64().unwrap_or(0.0) - 0.4).abs() < 1e-4,
            &size,
        );
    }

    // Sphere: Radius.
    let sp = r.exec(
        "resonite.shape_spawn",
        json!({ "shape": "sphere", "name": format!("{tag}-ball"), "radius": 0.2, "position": [0.6, 1, 2], "color": [0.1, 0.4, 1] }),
    );
    let ball = id_of(&sp, "slot_id");
    if let Some(s) = &ball {
        made.push(s.clone());
    }
    r.check("sphere spawned", sp.is_ok(), format!("{sp:?}"));
    if let Some(mesh) = id_of(&sp, "mesh_id") {
        let g = r.exec("resonite.component_get", json!({ "component_id": mesh }));
        let rad = g
            .as_ref()
            .map(|v| v["component"]["members"]["Radius"]["value"].clone())
            .unwrap_or_default();
        r.check(
            "SphereMesh.Radius reads back",
            (rad.as_f64().unwrap_or(0.0) - 0.2).abs() < 1e-4,
            &rad,
        );
    }

    // Slot update: rename, move and disable, then read back.
    if let Some(ball) = &ball {
        let u = r.exec(
            "resonite.slot_update",
            json!({ "slot_id": ball, "name": format!("{tag}-ball2"), "position": [0.6, 1.5, 2], "active": false }),
        );
        r.check("slot update accepted", u.is_ok(), format!("{u:?}"));
        let g = r
            .exec("resonite.slot_get", json!({ "slot_id": ball }))
            .unwrap_or_default();
        let s = &g["slot"];
        r.check(
            "rename reads back",
            s["name"]["value"] == format!("{tag}-ball2").as_str(),
            &s["name"],
        );
        r.check(
            "move reads back",
            (s["position"]["value"]["y"].as_f64().unwrap_or(0.0) - 1.5).abs() < 1e-4,
            &s["position"],
        );
        r.check(
            "disable reads back (isActive)",
            s["isActive"]["value"] == false,
            &s["isActive"],
        );
    }

    // Plain slot plus a component with members.
    let sl = r.exec(
        "resonite.slot_add",
        json!({ "name": format!("{tag}-slot"), "position": [-0.6, 1, 2] }),
    );
    let slot = id_of(&sl, "slot_id");
    if let Some(s) = &slot {
        made.push(s.clone());
    }
    r.check("slot added", slot.is_some(), format!("{sl:?}"));
    if let Some(slot) = &slot {
        let ca = r.exec(
            "resonite.component_add",
            json!({ "slot_id": slot, "component_type": "[FrooxEngine]FrooxEngine.Grabbable" }),
        );
        let cid = id_of(&ca, "component_id");
        r.check("Grabbable attached", cid.is_some(), format!("{ca:?}"));
        if let Some(cid) = cid {
            let rm = r.exec("resonite.component_remove", json!({ "component_id": cid }));
            r.check("component removed", rm.is_ok(), format!("{rm:?}"));
        }
    }

    // Component type browser: whatever shape the reply has, it must not be empty.
    let t = r.exec("resonite.component_types", json!({}));
    r.check(
        "component types listed",
        t.as_ref().is_ok_and(|v| {
            v.as_object().is_some_and(|o| !o.is_empty())
                || v.as_array().is_some_and(|a| !a.is_empty())
        }),
        format!("{t:?}"),
    );

    // Mesh import: one triangle.
    let m = r.exec(
        "resonite.mesh_import",
        json!({
            "name": format!("{tag}-tri"),
            "position": [0, 2, 2],
            "vertices": [
                { "position": { "x": 0, "y": 0, "z": 0 } },
                { "position": { "x": 0.5, "y": 0, "z": 0 } },
                { "position": { "x": 0, "y": 0.5, "z": 0 } }
            ],
            "submeshes": [{ "$type": "triangles", "triangles": [0, 1, 2] }],
            "color": [0.2, 0.9, 0.2]
        }),
    );
    if let Some(s) = id_of(&m, "slot_id") {
        made.push(s);
    }
    r.check("mesh imported", m.is_ok(), format!("{m:?}"));

    // Root cannot be removed.
    let rr = r.exec("resonite.slot_remove", json!({ "slot_id": "Root" }));
    r.check("root removal refused", rr.is_err(), format!("{rr:?}"));

    // Clean up and confirm.
    for id in &made {
        let d = r.exec("resonite.slot_remove", json!({ "slot_id": id }));
        r.check("slot removed", d.is_ok(), format!("{id}: {d:?}"));
    }
    let root = r
        .exec("resonite.slot_get", json!({ "depth": 1 }))
        .unwrap_or_default();
    let left: Vec<Value> = root["slot"]["children"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|c| {
            c["name"]["value"]
                .as_str()
                .is_some_and(|n| n.starts_with(&tag))
        })
        .collect();
    r.check("nothing of ours left", left.is_empty(), left.len());

    let failed: Vec<&String> = r.checks.iter().filter(|c| !c.1).map(|c| &c.0).collect();
    println!(
        "\n{}/{} checks passed",
        r.checks.len() - failed.len(),
        r.checks.len()
    );
    assert!(failed.is_empty(), "failed: {failed:?}");
}
