//! Building blocks over a [`Client`]: slots, components, and one-call spawns.

use crate::link::Client;
use crate::{list, members, reference, val, xyz, ResoniteError, Result};
use serde_json::{json, Map, Value};

pub const STATIC_MESH: &str = "[FrooxEngine]FrooxEngine.StaticMesh";
pub const MESH_RENDERER: &str = "[FrooxEngine]FrooxEngine.MeshRenderer";
pub const PBS_METALLIC: &str = "[FrooxEngine]FrooxEngine.PBS_Metallic";
pub const BOX_MESH: &str = "[FrooxEngine]FrooxEngine.BoxMesh";
pub const SPHERE_MESH: &str = "[FrooxEngine]FrooxEngine.SphereMesh";

/// Deepest `getSlot` allowed: a full-subtree read (depth -1) kills the connection
/// (resonite-mcp, live 2026-09).
pub const MAX_DEPTH: i64 = 3;

fn fields(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn entity_id(reply: &Value, what: &str) -> Result<String> {
    reply
        .get("entityId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| ResoniteError::Link(format!("{what}: reply has no entityId: {reply}")))
}

fn data(reply: Value) -> Value {
    match reply.get("data") {
        Some(d) => d.clone(),
        None => reply,
    }
}

/// Where and how to place a new slot.
#[derive(Debug, Clone, Default)]
pub struct Placement {
    pub parent: Option<String>,
    pub position: Option<[f64; 3]>,
    /// Quaternion x, y, z, w.
    pub rotation: Option<[f64; 4]>,
    pub scale: Option<[f64; 3]>,
}

pub fn add_slot(c: &mut Client, name: &str, at: &Placement) -> Result<String> {
    let mut d = Map::new();
    d.insert("name".into(), val("string", json!(name)));
    if let Some(p) = &at.parent {
        d.insert("parent".into(), reference(p));
    }
    if let Some(p) = at.position {
        d.insert("position".into(), val("float3", xyz(p)));
    }
    if let Some(r) = at.rotation {
        d.insert(
            "rotation".into(),
            val(
                "floatQ",
                json!({ "x": r[0], "y": r[1], "z": r[2], "w": r[3] }),
            ),
        );
    }
    if let Some(s) = at.scale {
        d.insert("scale".into(), val("float3", xyz(s)));
    }
    let reply = c.request("addSlot", fields(json!({ "data": d })))?;
    entity_id(&reply, "addSlot")
}

pub fn get_slot(c: &mut Client, id: &str, depth: i64, components: bool) -> Result<Value> {
    if !(0..=MAX_DEPTH).contains(&depth) {
        return Err(ResoniteError::Invalid(format!(
            "depth must be 0..={MAX_DEPTH} (a full-subtree read drops the ResoniteLink connection); walk deeper slots one by one"
        )));
    }
    let reply = c.request(
        "getSlot",
        fields(json!({ "slotId": id, "depth": depth, "includeComponentData": components })),
    )?;
    Ok(data(reply))
}

/// Change some slot fields. `active` maps to the slot's `isActive`.
pub fn update_slot(
    c: &mut Client,
    id: &str,
    name: Option<&str>,
    at: &Placement,
    active: Option<bool>,
) -> Result<()> {
    let mut d = Map::new();
    d.insert("id".into(), json!(id));
    if let Some(n) = name {
        d.insert("name".into(), val("string", json!(n)));
    }
    if let Some(p) = &at.parent {
        d.insert("parent".into(), reference(p));
    }
    if let Some(p) = at.position {
        d.insert("position".into(), val("float3", xyz(p)));
    }
    if let Some(r) = at.rotation {
        d.insert(
            "rotation".into(),
            val(
                "floatQ",
                json!({ "x": r[0], "y": r[1], "z": r[2], "w": r[3] }),
            ),
        );
    }
    if let Some(s) = at.scale {
        d.insert("scale".into(), val("float3", xyz(s)));
    }
    if let Some(a) = active {
        d.insert("isActive".into(), val("bool", json!(a)));
    }
    if d.len() == 1 {
        return Err(ResoniteError::Invalid("nothing to change".into()));
    }
    c.request("updateSlot", fields(json!({ "data": d })))?;
    Ok(())
}

pub fn remove_slot(c: &mut Client, id: &str) -> Result<()> {
    if id == "Root" {
        return Err(ResoniteError::Invalid(
            "refusing to remove the world root".into(),
        ));
    }
    c.request("removeSlot", fields(json!({ "slotId": id })))?;
    Ok(())
}

/// Attach a component. `members` values are encoded with [`crate::auto`].
pub fn add_component(
    c: &mut Client,
    slot: &str,
    ty: &str,
    m: &Map<String, Value>,
) -> Result<String> {
    let mut d = Map::new();
    d.insert("componentType".into(), json!(ty));
    if !m.is_empty() {
        d.insert("members".into(), Value::Object(members(m)?));
    }
    let reply = c.request(
        "addComponent",
        fields(json!({ "containerSlotId": slot, "data": d })),
    )?;
    entity_id(&reply, "addComponent")
}

pub fn get_component(c: &mut Client, id: &str) -> Result<Value> {
    Ok(data(c.request(
        "getComponent",
        fields(json!({ "componentId": id })),
    )?))
}

pub fn update_component(c: &mut Client, id: &str, m: &Map<String, Value>) -> Result<()> {
    if m.is_empty() {
        return Err(ResoniteError::Invalid("no members to change".into()));
    }
    c.request(
        "updateComponent",
        fields(json!({ "data": { "id": id, "members": members(m)? } })),
    )?;
    Ok(())
}

pub fn remove_component(c: &mut Client, id: &str) -> Result<()> {
    c.request("removeComponent", fields(json!({ "componentId": id })))?;
    Ok(())
}

pub fn component_types(c: &mut Client, category: Option<&str>) -> Result<Value> {
    let mut f = Map::new();
    if let Some(cat) = category {
        f.insert("categoryPath".into(), json!(cat));
    }
    c.request("getComponentTypeList", f)
}

/// A procedural primitive.
#[derive(Debug, Clone, Copy)]
pub enum Shape {
    Box { size: [f64; 3] },
    Sphere { radius: f64 },
}

fn add_material(c: &mut Client, slot: &str, renderer: &str, rgba: [f64; 4]) -> Result<String> {
    let mut m = Map::new();
    m.insert(
        "AlbedoColor".into(),
        val(
            "colorX",
            json!({ "r": rgba[0], "g": rgba[1], "b": rgba[2], "a": rgba[3] }),
        ),
    );
    let material = add_component(c, slot, PBS_METALLIC, &m)?;
    let mut r = Map::new();
    r.insert("Materials".into(), list(vec![reference(&material)]));
    update_component(c, renderer, &r)?;
    Ok(material)
}

/// A visible box or sphere: slot + procedural mesh + MeshRenderer + PBS_Metallic material.
pub fn spawn_shape(
    c: &mut Client,
    name: &str,
    shape: Shape,
    at: &Placement,
    rgba: [f64; 4],
) -> Result<Value> {
    let slot = add_slot(c, name, at)?;
    let (ty, members_) = match shape {
        Shape::Box { size } => (BOX_MESH, json!({ "Size": val("float3", xyz(size)) })),
        Shape::Sphere { radius } => (
            SPHERE_MESH,
            json!({ "Radius": val("float", json!(radius)) }),
        ),
    };
    let mesh = add_component(c, &slot, ty, &fields(members_))?;
    let mut r = Map::new();
    r.insert("Mesh".into(), reference(&mesh));
    let renderer = add_component(c, &slot, MESH_RENDERER, &r)?;
    let material = add_material(c, &slot, &renderer, rgba)?;
    Ok(
        json!({ "slot_id": slot, "mesh_id": mesh, "renderer_id": renderer, "material_id": material }),
    )
}

/// Import mesh-JSON and wire StaticMesh -> MeshRenderer (-> PBS_Metallic when `rgba` is
/// given). Note: the running importer drops UVs and vertex colors (resonite-mcp, live).
pub fn spawn_mesh(
    c: &mut Client,
    name: &str,
    vertices: &Value,
    submeshes: &Value,
    at: &Placement,
    rgba: Option<[f64; 4]>,
) -> Result<Value> {
    if !vertices.as_array().is_some_and(|v| !v.is_empty())
        || !submeshes.as_array().is_some_and(|s| !s.is_empty())
    {
        return Err(ResoniteError::Invalid(
            "vertices and submeshes must be non-empty lists".into(),
        ));
    }
    let reply = c.request(
        "importMeshJSON",
        fields(json!({ "vertices": vertices, "submeshes": submeshes })),
    )?;
    let url = reply
        .get("assetURL")
        .and_then(Value::as_str)
        .ok_or_else(|| ResoniteError::Link(format!("importMeshJSON: no assetURL in {reply}")))?
        .to_string();
    let slot = add_slot(c, name, at)?;
    let mut m = Map::new();
    m.insert("URL".into(), val("Uri", json!(url)));
    let mesh = add_component(c, &slot, STATIC_MESH, &m)?;
    let mut r = Map::new();
    r.insert("Mesh".into(), reference(&mesh));
    let renderer = add_component(c, &slot, MESH_RENDERER, &r)?;
    let mut out =
        json!({ "slot_id": slot, "asset_url": url, "mesh_id": mesh, "renderer_id": renderer });
    if let Some(rgba) = rgba {
        out["material_id"] = json!(add_material(c, &slot, &renderer, rgba)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::fake::{start, World};
    use std::sync::{Arc, Mutex};

    fn client() -> (Client, Arc<Mutex<World>>) {
        let world = Arc::new(Mutex::new(World::default()));
        let port = start(world.clone());
        (Client::connect_host("127.0.0.1", port).unwrap(), world)
    }

    #[test]
    fn spawn_box_wires_mesh_renderer_and_material() {
        let (mut c, world) = client();
        let at = Placement {
            position: Some([1.0, 2.0, 3.0]),
            ..Default::default()
        };
        let r = spawn_shape(
            &mut c,
            "crate",
            Shape::Box {
                size: [1.0, 0.5, 1.0],
            },
            &at,
            [1.0, 0.5, 0.0, 1.0],
        )
        .unwrap();
        let w = world.lock().unwrap();
        let slot = &w.slots[r["slot_id"].as_str().unwrap()];
        assert_eq!(slot["position"]["value"]["z"], 3.0);
        let renderer = &w.components[r["renderer_id"].as_str().unwrap()];
        assert_eq!(renderer["members"]["Mesh"]["targetId"], r["mesh_id"]);
        assert_eq!(
            renderer["members"]["Materials"]["elements"][0]["targetId"],
            r["material_id"]
        );
        let mesh = &w.components[r["mesh_id"].as_str().unwrap()];
        assert_eq!(mesh["componentType"], BOX_MESH);
        assert_eq!(mesh["members"]["Size"]["value"]["y"], 0.5);
    }

    #[test]
    fn mesh_import_uses_the_asset_url_and_validates_input() {
        let (mut c, world) = client();
        let v = json!([{ "position": { "x": 0, "y": 0, "z": 0 } }, { "position": { "x": 1, "y": 0, "z": 0 } }, { "position": { "x": 0, "y": 1, "z": 0 } }]);
        let s = json!([{ "$type": "triangles", "triangles": [{ "vertex0Index": 0, "vertex1Index": 1, "vertex2Index": 2 }] }]);
        let r = spawn_mesh(&mut c, "tri", &v, &s, &Placement::default(), None).unwrap();
        assert_eq!(r["asset_url"], "local://fake/mesh.meshx");
        assert!(r.get("material_id").is_none());
        let w = world.lock().unwrap();
        assert_eq!(
            w.components[r["mesh_id"].as_str().unwrap()]["members"]["URL"]["$type"],
            "Uri"
        );
        drop(w);
        assert!(spawn_mesh(&mut c, "x", &json!([]), &s, &Placement::default(), None).is_err());
    }

    #[test]
    fn slot_and_component_lifecycle_with_guards() {
        let (mut c, _w) = client();
        let id = add_slot(&mut c, "a", &Placement::default()).unwrap();
        update_slot(&mut c, &id, Some("b"), &Placement::default(), Some(false)).unwrap();
        let s = get_slot(&mut c, &id, 0, false).unwrap();
        assert_eq!(s["name"]["value"], "b");
        assert_eq!(s["isActive"]["value"], false);
        assert!(update_slot(&mut c, &id, None, &Placement::default(), None).is_err());
        assert!(get_slot(&mut c, "Root", -1, false).is_err());
        assert!(get_slot(&mut c, "Root", 4, false).is_err());
        assert!(remove_slot(&mut c, "Root").is_err());
        let mut m = Map::new();
        m.insert("Scalable".into(), json!(true));
        let comp = add_component(&mut c, &id, "[FrooxEngine]FrooxEngine.Grabbable", &m).unwrap();
        assert_eq!(
            get_component(&mut c, &comp).unwrap()["members"]["Scalable"]["$type"],
            "bool"
        );
        remove_component(&mut c, &comp).unwrap();
        assert!(get_component(&mut c, &comp).is_err());
        remove_slot(&mut c, &id).unwrap();
        assert!(get_slot(&mut c, &id, 0, false).is_err());
    }
}
