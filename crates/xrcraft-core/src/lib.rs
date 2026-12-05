//! XRCraft L1: the command bus. The CLI, the MCP server and the egui app all call
//! [`Session::execute`] with a command id from [`catalog`] and JSON arguments.
//!
//! Platform drivers live in their own crates; Overte is the first (`xrcraft-overte`).
//! Commands are namespaced by platform (`overte.*`) so Resonite and VRChat can follow.

use serde_json::{json, Map, Value};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use xrcraft_overte::domain::DomainAdmin;
use xrcraft_overte::hub::Hub;
use xrcraft_overte::zone::ZoneSpec;
use xrcraft_overte::{rgb01, scene, vec3, vec3_arg, zone, OverteError};

/// Default bridge hub port (master craft plan, VRCraft row: 14119).
pub const DEFAULT_BRIDGE_PORT: u16 = 14119;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("{0}")]
    Overte(#[from] OverteError),
    #[error("invalid: {0}")]
    Invalid(String),
    #[error("unknown command: {0}")]
    Unknown(String),
    #[error("bridge_hub_down: {0}")]
    HubDown(String),
    #[error("outside_automation_root: {0}")]
    OutsideRoot(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;

// -- catalog ----------------------------------------------------------------------------

/// One parameter of a command.
pub struct Param {
    pub name: &'static str,
    /// JSON schema type: string, number, integer, boolean, array, object.
    pub ty: &'static str,
    pub required: bool,
    pub help: &'static str,
}

const fn p(name: &'static str, ty: &'static str, required: bool, help: &'static str) -> Param {
    Param {
        name,
        ty,
        required,
        help,
    }
}

/// One command of the bus.
pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub params: &'static [Param],
    pub read_only: bool,
    pub destructive: bool,
}

impl CommandSpec {
    pub fn input_schema(&self) -> Value {
        let mut props = Map::new();
        let mut required = Vec::new();
        for prm in self.params {
            let mut s = json!({ "type": prm.ty, "description": prm.help });
            if prm.ty == "array" {
                s["items"] = json!({});
            }
            props.insert(prm.name.into(), s);
            if prm.required {
                required.push(Value::String(prm.name.into()));
            }
        }
        json!({ "type": "object", "properties": props, "required": required })
    }
}

const VEC: &str = "array";

static CATALOG: &[CommandSpec] = &[
    CommandSpec { id: "craft.health", label: "XRCraft is running: version, bridge hub port, connected bridges.", params: &[], read_only: true, destructive: false },
    CommandSpec { id: "xrcraft.skill_read", label: "Read a bundled skill (how to build worlds with XRCraft).", params: &[p("name", "string", false, "Skill name; default xrcraft-overte")], read_only: true, destructive: false },
    CommandSpec { id: "overte.domain_status", label: "Overte domain-server: connected nodes (entity server, mixers, agents).", params: &[], read_only: true, destructive: false },
    CommandSpec { id: "overte.bridge_status", label: "Which bridges are connected (agent = headless, interface = desktop) and the bridge URL.", params: &[], read_only: true, destructive: false },
    CommandSpec { id: "overte.bridge_install", label: "Register the bridge as a domain persistent script so it runs headless (read back before success).", params: &[], read_only: false, destructive: false },
    CommandSpec { id: "overte.bridge_uninstall", label: "Remove this XRCraft's bridge from the domain's persistent scripts (read back before success).", params: &[], read_only: false, destructive: false },
    CommandSpec { id: "overte.entity_spawn", label: "Create an entity (Box, Sphere, Shape, Model, Light, Text, Web, ...). Headless: give a position.", params: &[
        p("type", "string", true, "Entity type"), p("name", "string", false, "Entity name"),
        p("position", VEC, false, "[x, y, z] world position (required headless)"), p("dimensions", VEC, false, "[x, y, z] box size in meters; omit for natural size"),
        p("color", VEC, false, "[r, g, b] 0.0-1.0"), p("model_url", "string", false, "GLB/FBX/OBJ URL for Model"),
        p("script_url", "string", false, "Client entity script URL"), p("parent_id", "string", false, "Parent entity id"),
        p("extra", "object", false, "Other Overte entity properties, merged verbatim"),
    ], read_only: false, destructive: false },
    CommandSpec { id: "overte.entity_get", label: "Read one entity's live properties.", params: &[p("entity_id", "string", true, "Entity id"), p("properties", VEC, false, "Property names; omit for common fields")], read_only: true, destructive: false },
    CommandSpec { id: "overte.entity_update", label: "Move, resize, recolor, re-parent, show or hide an entity.", params: &[
        p("entity_id", "string", true, "Entity id"), p("position", VEC, false, "[x, y, z]"), p("dimensions", VEC, false, "[x, y, z]"),
        p("color", VEC, false, "[r, g, b] 0.0-1.0"), p("visible", "boolean", false, "Show or hide"), p("parent_id", "string", false, "New parent id"),
        p("extra", "object", false, "Other properties, merged verbatim"),
    ], read_only: false, destructive: false },
    CommandSpec { id: "overte.entity_delete", label: "Delete an entity. No undo.", params: &[p("entity_id", "string", true, "Entity id")], read_only: false, destructive: true },
    CommandSpec { id: "overte.nearby", label: "Find live entities near a point, optionally by type or name.", params: &[
        p("position", VEC, false, "[x, y, z]; omit to search around the Interface avatar"), p("radius", "number", false, "Meters, default 20"),
        p("entity_type", "string", false, "Only this type"), p("name_contains", "string", false, "Only names containing this (case-insensitive)"),
    ], read_only: true, destructive: false },
    CommandSpec { id: "overte.script_inject", label: "Attach a script to an entity: client (each visitor) or server (entity-script-server).", params: &[
        p("entity_id", "string", true, "Entity id"), p("script_url", "string", true, "Script URL"),
        p("script_data", "object", false, "Stored in userData"), p("server", "boolean", false, "true: serverScripts"),
    ], read_only: false, destructive: false },
    CommandSpec { id: "overte.script_status", label: "Server-script run state and error. Needs the Interface bridge (agents crash on this call).", params: &[p("entity_id", "string", true, "Entity id")], read_only: true, destructive: false },
    CommandSpec { id: "overte.zone_spawn", label: "Create a Zone: skybox (panorama or color), sun, ambient light, haze.", params: &[
        p("position", VEC, true, "Zone center"), p("name", "string", false, "Default Zone"), p("dimensions", VEC, false, "Default [50, 50, 50]"),
        p("skybox_url", "string", false, "Panorama (2:1) or cube map URL"), p("skybox_color", VEC, false, "[r, g, b] 0.0-1.0"),
        p("key_light_color", VEC, false, "Sun color"), p("key_light_intensity", "number", false, "Sun intensity"), p("key_light_direction", VEC, false, "Sun direction"),
        p("ambient_intensity", "number", false, "Omit to inherit"), p("ambient_url", "string", false, "Defaults to the skybox image"),
        p("haze", "boolean", false, "Distance haze"), p("extra", "object", false, "Other Zone properties"),
    ], read_only: false, destructive: false },
    CommandSpec { id: "overte.scene_import", label: "Create many entities, parents first, id/parentID remapped. From JSON or a file under the read root.", params: &[
        p("entities", VEC, false, "Entity objects, or give path"), p("path", "string", false, "Scene JSON file under --automation-read-root"),
        p("offset", VEC, false, "Added to every world position"), p("name_prefix", "string", false, "Prefix for every name"),
    ], read_only: false, destructive: false },
    CommandSpec { id: "overte.content_backups", label: "The domain's content archives (entities, asset mappings, content settings), newest first.", params: &[], read_only: true, destructive: false },
    CommandSpec { id: "overte.content_backup_create", label: "Take a content backup now.", params: &[p("name", "string", true, "Letters, digits, - and _")], read_only: false, destructive: false },
    CommandSpec { id: "overte.content_backup_restore", label: "Replace the domain's content with a backup. Requires confirm=true.", params: &[p("backup_id", "string", true, "Backup id"), p("confirm", "boolean", true, "Must be true")], read_only: false, destructive: true },
    CommandSpec { id: "overte.content_backup_delete", label: "Delete a content backup. No undo.", params: &[p("backup_id", "string", true, "Backup id")], read_only: false, destructive: true },
    CommandSpec { id: "overte.permissions", label: "Standard-rank permissions (anonymous, friends, localhost, logged-in).", params: &[], read_only: true, destructive: false },
    CommandSpec { id: "overte.permissions_set", label: "Change some flags of one standard rank (read back before success).", params: &[p("rank", "string", true, "anonymous, friends, localhost, logged-in"), p("permissions", "object", true, "{flag: bool}")], read_only: false, destructive: false },
];

pub fn catalog() -> &'static [CommandSpec] {
    CATALOG
}

// -- skills -------------------------------------------------------------------------------

pub struct Skill {
    pub name: &'static str,
    pub uri: &'static str,
    pub description: &'static str,
    pub text: &'static str,
}

static SKILLS: &[Skill] = &[Skill {
    name: "xrcraft-overte",
    uri: "skill://xrcraft-overte/SKILL.md",
    description: "Building and administering Overte worlds with XRCraft",
    text: include_str!("../../../skills/xrcraft-overte/SKILL.md"),
}];

pub fn skills() -> &'static [Skill] {
    SKILLS
}

// -- session ------------------------------------------------------------------------------

/// How a session starts.
pub struct Config {
    /// Where the bridge hub listens. None: no hub (domain-admin commands only).
    pub bridge_bind: Option<SocketAddr>,
    pub token: String,
    /// Files may be read only under this directory (MCP `--automation-read-root`).
    pub read_root: Option<PathBuf>,
    /// How long bridge commands wait for a bridge to connect.
    pub bridge_wait: Duration,
    /// Reply timeout for one bridge command.
    pub bridge_timeout: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bridge_bind: Some(SocketAddr::from(([127, 0, 0, 1], DEFAULT_BRIDGE_PORT))),
            token: xrcraft_overte::hub::new_token(),
            read_root: None,
            bridge_wait: Duration::ZERO,
            bridge_timeout: Duration::from_secs(10),
        }
    }
}

pub struct Session {
    pub domain: DomainAdmin,
    hub: Option<Hub>,
    hub_error: Option<String>,
    cfg: Config,
}

impl Session {
    pub fn new(cfg: Config) -> Self {
        Self::with_domain(cfg, DomainAdmin::from_env())
    }

    pub fn with_domain(cfg: Config, domain: DomainAdmin) -> Self {
        let (hub, hub_error) = match cfg.bridge_bind {
            None => (None, Some("bridge hub not started".to_string())),
            Some(addr) => match Hub::start(addr, cfg.token.clone()) {
                Ok(h) => (Some(h), None),
                Err(e) => (
                    None,
                    Some(format!(
                        "could not listen on {addr} ({e}); is another XRCraft (app or MCP) already running?"
                    )),
                ),
            },
        };
        Self {
            domain,
            hub,
            hub_error,
            cfg,
        }
    }

    pub fn hub(&self) -> Option<&Hub> {
        self.hub.as_ref()
    }

    fn need_hub(&self) -> Result<&Hub> {
        self.hub.as_ref().ok_or_else(|| {
            CoreError::HubDown(
                self.hub_error
                    .clone()
                    .unwrap_or_else(|| "not started".into()),
            )
        })
    }

    fn bridge(&self, action: &str, payload: Value, timeout: Duration) -> Result<Value> {
        let hub = self.need_hub()?;
        if !hub.connected() && !self.cfg.bridge_wait.is_zero() {
            hub.wait_for(None, self.cfg.bridge_wait);
        }
        Ok(hub.send(action, payload, timeout)?)
    }

    pub fn execute(&mut self, id: &str, args: &Value) -> Result<Value> {
        let a = Args(args);
        let t = self.cfg.bridge_timeout;
        match id {
            "craft.health" => Ok(json!({
                "ok": true,
                "app": "xrcraft",
                "version": env!("CARGO_PKG_VERSION"),
                "bridge_hub": self.hub.as_ref().map(|h| h.addr().to_string()),
                "bridge_hub_error": self.hub_error,
                "bridges": self.hub.as_ref().map(|h| h.status()["bridges"].clone()),
            })),
            "xrcraft.skill_read" => {
                let name = a.str_opt("name")?.unwrap_or("xrcraft-overte");
                SKILLS
                    .iter()
                    .find(|s| s.name == name)
                    .map(|s| json!({ "name": s.name, "text": s.text }))
                    .ok_or_else(|| CoreError::Invalid(format!("no skill named {name}")))
            }
            "overte.domain_status" => {
                let nodes = self.domain.nodes()?;
                let types: Vec<Value> = nodes
                    .as_array()
                    .map(|n| n.iter().filter_map(|x| x.get("type").cloned()).collect())
                    .unwrap_or_default();
                Ok(
                    json!({ "domain": self.domain.base(), "node_count": types.len(), "node_types": types, "nodes": nodes }),
                )
            }
            "overte.bridge_status" => match &self.hub {
                Some(h) => Ok(h.status()),
                None => Ok(
                    json!({ "connected": false, "bridge": null, "bridges": {}, "error": self.hub_error }),
                ),
            },
            "overte.bridge_install" => {
                let url = self.need_hub()?.script_url();
                let changed = self.domain.install_persistent_script(&url)?;
                Ok(json!({
                    "changed": changed,
                    "script_url": url,
                    "next": if changed { "the domain-server restarts to apply this; an assignment-client then runs the bridge and it connects (overte.bridge_status)" } else { "already registered" },
                }))
            }
            "overte.bridge_uninstall" => {
                let url = self.need_hub()?.script_url();
                let changed = self.domain.uninstall_persistent_script(&url)?;
                Ok(json!({ "changed": changed, "script_url": url }))
            }
            "overte.entity_spawn" => {
                let mut props = Map::new();
                props.insert("type".into(), Value::String(a.str("type")?.into()));
                if let Some(n) = a.str_opt("name")? {
                    props.insert("name".into(), Value::String(n.into()));
                }
                a.put_vec(&mut props, "position", "position")?;
                a.put_vec(&mut props, "dimensions", "dimensions")?;
                a.put_color(&mut props, "color")?;
                a.put_str(&mut props, "model_url", "modelURL")?;
                a.put_str(&mut props, "script_url", "script")?;
                a.put_str(&mut props, "parent_id", "parentID")?;
                xrcraft_overte::merge_extra(&mut props, args.get("extra"));
                let r = self.bridge("spawn", json!({ "properties": props }), t)?;
                Ok(json!({ "entity_id": r.get("entity_id"), "bridge_mode": r.get("mode") }))
            }
            "overte.entity_get" => {
                let mut payload = json!({ "entity_id": a.str("entity_id")? });
                if let Some(list) = args.get("properties").filter(|v| v.is_array()) {
                    payload["properties"] = list.clone();
                }
                let r = self.bridge("get_entity", payload, t)?;
                Ok(json!({ "properties": r.get("properties") }))
            }
            "overte.entity_update" => {
                let mut props = Map::new();
                a.put_vec(&mut props, "position", "position")?;
                a.put_vec(&mut props, "dimensions", "dimensions")?;
                a.put_color(&mut props, "color")?;
                a.put_str(&mut props, "parent_id", "parentID")?;
                if let Some(v) = args.get("visible").and_then(Value::as_bool) {
                    props.insert("visible".into(), Value::Bool(v));
                }
                xrcraft_overte::merge_extra(&mut props, args.get("extra"));
                if props.is_empty() {
                    return Err(CoreError::Invalid("nothing to change".into()));
                }
                let entity_id = a.str("entity_id")?;
                self.bridge(
                    "update",
                    json!({ "entity_id": entity_id, "properties": props }),
                    t,
                )?;
                Ok(json!({ "updated": entity_id, "changed": props.keys().collect::<Vec<_>>() }))
            }
            "overte.entity_delete" => {
                let entity_id = a.str("entity_id")?;
                self.bridge("delete", json!({ "entity_id": entity_id }), t)?;
                Ok(json!({ "deleted": entity_id }))
            }
            "overte.nearby" => {
                let mut payload = json!({ "radius": a.num_opt("radius")?.unwrap_or(20.0) });
                if let Some(pos) = args.get("position") {
                    payload["position"] = vec3(vec3_arg(pos, "position")?);
                }
                for k in ["entity_type", "name_contains"] {
                    if let Some(v) = a.str_opt(k)? {
                        payload[k] = Value::String(v.into());
                    }
                }
                let r = self.bridge("find_nearby", payload, t)?;
                let items = r.get("items").cloned().unwrap_or_else(|| json!([]));
                let count = items.as_array().map_or(0, Vec::len);
                Ok(json!({ "items": items, "count": count, "bridge_mode": r.get("mode") }))
            }
            "overte.script_inject" => {
                let server = args.get("server").and_then(Value::as_bool).unwrap_or(false);
                let payload = json!({
                    "entity_id": a.str("entity_id")?,
                    "script_url": a.str("script_url")?,
                    "script_data": args.get("script_data").cloned().unwrap_or_else(|| json!({})),
                    "server": server,
                });
                self.bridge("inject", payload, t)?;
                Ok(json!({ "injected": true, "server": server }))
            }
            "overte.script_status" => {
                let r = self.bridge(
                    "server_script_status",
                    json!({ "entity_id": a.str("entity_id")? }),
                    t,
                )?;
                let err = r
                    .get("error_info")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                Ok(
                    json!({ "is_running": r.get("is_running"), "script_status": r.get("script_status"), "error": err }),
                )
            }
            "overte.zone_spawn" => {
                let d = ZoneSpec::default();
                let spec = ZoneSpec {
                    name: a.str_opt("name")?.unwrap_or("Zone").to_string(),
                    position: vec3_arg(args.get("position").unwrap_or(&Value::Null), "position")?,
                    dimensions: a.vec_or("dimensions", d.dimensions)?,
                    skybox_url: a.str_opt("skybox_url")?.map(str::to_string),
                    skybox_color: a.vec_or("skybox_color", d.skybox_color)?,
                    key_light_color: a.vec_or("key_light_color", d.key_light_color)?,
                    key_light_intensity: a
                        .num_opt("key_light_intensity")?
                        .unwrap_or(d.key_light_intensity),
                    key_light_direction: a.vec_or("key_light_direction", d.key_light_direction)?,
                    ambient_intensity: a.num_opt("ambient_intensity")?,
                    ambient_url: a.str_opt("ambient_url")?.map(str::to_string),
                    haze: args.get("haze").and_then(Value::as_bool).unwrap_or(false),
                    extra: args.get("extra").cloned(),
                };
                let props = zone::properties(&spec);
                let r = self.bridge("spawn", json!({ "properties": props }), t)?;
                Ok(json!({ "entity_id": r.get("entity_id"), "properties": props }))
            }
            "overte.scene_import" => self.scene_import(args),
            "overte.content_backups" => Ok(self.domain.backups()?),
            "overte.content_backup_create" => {
                Ok(json!({ "backup": self.domain.backup_create(a.str("name")?)? }))
            }
            "overte.content_backup_restore" => {
                let id = a.str("backup_id")?;
                let confirm = args
                    .get("confirm")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let installed = self.domain.backup_restore(id, confirm)?;
                Ok(json!({ "restored": id, "installed_content": installed }))
            }
            "overte.content_backup_delete" => {
                let id = a.str("backup_id")?;
                self.domain.backup_delete(id)?;
                Ok(json!({ "deleted": id }))
            }
            "overte.permissions" => Ok(json!({ "standard": self.domain.permissions()? })),
            "overte.permissions_set" => {
                let changes = args
                    .get("permissions")
                    .and_then(Value::as_object)
                    .ok_or_else(|| {
                        CoreError::Invalid("permissions must be an object {flag: bool}".into())
                    })?;
                Ok(self.domain.permissions_set(a.str("rank")?, changes)?)
            }
            other => Err(CoreError::Unknown(other.to_string())),
        }
    }

    fn scene_import(&mut self, args: &Value) -> Result<Value> {
        let a = Args(args);
        let entities = match (args.get("entities"), a.str_opt("path")?) {
            (Some(e), _) => scene::entities_of(e)?,
            (None, Some(path)) => {
                let file = self.readable(Path::new(path))?;
                let text = std::fs::read_to_string(&file)
                    .map_err(|e| CoreError::Invalid(format!("{}: {e}", file.display())))?;
                let doc: Value = serde_json::from_str(&text).map_err(|e| {
                    CoreError::Invalid(format!("{}: not JSON: {e}", file.display()))
                })?;
                scene::entities_of(&doc)?
            }
            (None, None) => return Err(CoreError::Invalid("give entities or path".into())),
        };
        let offset = a.vec_or("offset", [0.0; 3])?;
        let plan = scene::plan(&entities, offset, a.str_opt("name_prefix")?)?;
        let mut new_ids: std::collections::HashMap<String, String> = Default::default();
        let mut created: Vec<Value> = Vec::new();
        for item in plan {
            let mut props = item.props;
            if let Some(parent) = &item.parent_in_scene {
                if let Some(nid) = new_ids.get(parent) {
                    props.insert("parentID".into(), Value::String(nid.clone()));
                }
            }
            let label = props
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("entity")
                .to_string();
            match self.bridge(
                "spawn",
                json!({ "properties": props }),
                self.cfg.bridge_timeout,
            ) {
                Ok(r) => {
                    let nid = r
                        .get("entity_id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if let Some(old) = &item.old_id {
                        new_ids.insert(old.clone(), nid.clone());
                    }
                    created.push(json!({ "old_id": item.old_id, "entity_id": nid, "name": label }));
                }
                Err(e) => {
                    return Err(CoreError::Invalid(format!(
                        "import stopped at {label}: {e}; already created (delete them to undo): {}",
                        Value::Array(created)
                    )))
                }
            }
        }
        Ok(json!({ "count": created.len(), "entities": created }))
    }

    /// `path` resolved and checked to be inside the read root.
    fn readable(&self, path: &Path) -> Result<PathBuf> {
        let root = self.cfg.read_root.as_ref().ok_or_else(|| {
            CoreError::OutsideRoot("no --automation-read-root given; file access is off".into())
        })?;
        let root = root
            .canonicalize()
            .map_err(|e| CoreError::OutsideRoot(format!("{}: {e}", root.display())))?;
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        };
        let full = full
            .canonicalize()
            .map_err(|e| CoreError::Invalid(format!("{}: {e}", full.display())))?;
        if full.starts_with(&root) {
            Ok(full)
        } else {
            Err(CoreError::OutsideRoot(format!(
                "{} is outside {}",
                full.display(),
                root.display()
            )))
        }
    }
}

/// Typed access to command arguments.
struct Args<'a>(&'a Value);

impl Args<'_> {
    fn str(&self, k: &str) -> Result<&str> {
        self.str_opt(k)?
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::Invalid(format!("{k} is required")))
    }
    fn str_opt(&self, k: &str) -> Result<Option<&str>> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s)),
            Some(_) => Err(CoreError::Invalid(format!("{k} must be a string"))),
        }
    }
    fn num_opt(&self, k: &str) -> Result<Option<f64>> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_f64()
                .map(Some)
                .ok_or_else(|| CoreError::Invalid(format!("{k} must be a number"))),
        }
    }
    fn vec_or(&self, k: &str, d: [f64; 3]) -> Result<[f64; 3]> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(d),
            Some(v) => Ok(vec3_arg(v, k)?),
        }
    }
    fn put_vec(&self, props: &mut Map<String, Value>, k: &str, as_: &str) -> Result<()> {
        if let Some(v) = self.0.get(k).filter(|v| !v.is_null()) {
            props.insert(as_.into(), vec3(vec3_arg(v, k)?));
        }
        Ok(())
    }
    fn put_color(&self, props: &mut Map<String, Value>, k: &str) -> Result<()> {
        if let Some(v) = self.0.get(k).filter(|v| !v.is_null()) {
            props.insert("color".into(), rgb01(vec3_arg(v, k)?));
        }
        Ok(())
    }
    fn put_str(&self, props: &mut Map<String, Value>, k: &str, as_: &str) -> Result<()> {
        if let Some(s) = self.str_opt(k)? {
            props.insert(as_.into(), Value::String(s.into()));
        }
        Ok(())
    }
}

/// Where runtime state lives: XRCRAFT_DATA_DIR, else %APPDATA%\xrcraft, else ~/.xrcraft.
pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("XRCRAFT_DATA_DIR") {
        return PathBuf::from(d);
    }
    if let Ok(a) = std::env::var("APPDATA") {
        return PathBuf::from(a).join("xrcraft");
    }
    std::env::var("HOME")
        .map(|h| PathBuf::from(h).join(".xrcraft"))
        .unwrap_or_else(|_| PathBuf::from(".xrcraft"))
}

/// The bridge handshake token, kept across restarts so a running headless bridge (which only
/// re-fetches the script when it restarts) keeps working. XRCRAFT_BRIDGE_TOKEN overrides.
pub fn load_or_create_token(dir: &Path) -> String {
    if let Ok(t) = std::env::var("XRCRAFT_BRIDGE_TOKEN") {
        if !t.is_empty() {
            return t;
        }
    }
    let file = dir.join("bridge_token");
    if let Ok(t) = std::fs::read_to_string(&file) {
        let t = t.trim().to_string();
        if !t.is_empty() {
            return t;
        }
    }
    let t = xrcraft_overte::hub::new_token();
    if std::fs::create_dir_all(dir).is_ok() {
        let _ = std::fs::write(&file, &t);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn offline(read_root: Option<PathBuf>) -> Session {
        Session::with_domain(
            Config {
                bridge_bind: Some(SocketAddr::from(([127, 0, 0, 1], 0))),
                token: "t".into(),
                read_root,
                ..Default::default()
            },
            DomainAdmin::new("http://127.0.0.1:9", "admin", "admin"),
        )
    }

    #[test]
    fn catalog_ids_are_unique_and_schemas_list_required_params() {
        let ids: HashSet<&str> = catalog().iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), catalog().len());
        let spawn = catalog()
            .iter()
            .find(|c| c.id == "overte.entity_spawn")
            .unwrap();
        assert_eq!(spawn.input_schema()["required"], json!(["type"]));
        assert!(catalog()
            .iter()
            .filter(|c| c.destructive)
            .all(|c| !c.read_only));
    }

    #[test]
    fn every_catalog_command_is_dispatched() {
        let mut s = offline(None);
        for c in catalog() {
            if let Err(CoreError::Unknown(id)) = s.execute(c.id, &json!({})) {
                panic!("catalog command {id} has no handler");
            }
        }
        assert!(matches!(
            s.execute("make.coffee", &json!({})),
            Err(CoreError::Unknown(_))
        ));
    }

    #[test]
    fn bridge_commands_without_a_bridge_say_so() {
        let mut s = offline(None);
        let err = s
            .execute(
                "overte.entity_spawn",
                &json!({ "type": "Box", "position": [0, 1, 0] }),
            )
            .unwrap_err()
            .to_string();
        assert!(err.starts_with("bridge_not_connected"), "{err}");
        let err = s
            .execute("overte.domain_status", &json!({}))
            .unwrap_err()
            .to_string();
        assert!(err.starts_with("domain_unreachable"), "{err}");
        assert!(s
            .execute(
                "overte.entity_spawn",
                &json!({ "type": "Box", "position": [1] })
            )
            .is_err());
    }

    #[test]
    fn scene_files_must_be_inside_the_read_root() {
        let base = std::env::temp_dir().join(format!("xrcraft-root-{}", std::process::id()));
        let root = base.join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(base.join("outside.json"), "[]").unwrap();
        std::fs::write(root.join("inside.json"), "[{\"type\": \"Box\"}]").unwrap();
        let mut none = offline(None);
        assert!(matches!(
            none.execute("overte.scene_import", &json!({ "path": "inside.json" })),
            Err(CoreError::OutsideRoot(_))
        ));
        let mut s = offline(Some(root.clone()));
        assert!(matches!(
            s.execute("overte.scene_import", &json!({ "path": "../outside.json" })),
            Err(CoreError::OutsideRoot(_))
        ));
        // Inside the root the file is read; the import then fails only for lack of a bridge.
        let err = s
            .execute("overte.scene_import", &json!({ "path": "inside.json" }))
            .unwrap_err()
            .to_string();
        assert!(err.contains("bridge_not_connected"), "{err}");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn health_reports_the_hub_and_skills_are_readable() {
        let mut s = offline(None);
        let h = s.execute("craft.health", &json!({})).unwrap();
        assert_eq!(h["ok"], true);
        assert!(h["bridge_hub"].as_str().unwrap().starts_with("127.0.0.1:"));
        let sk = s.execute("xrcraft.skill_read", &json!({})).unwrap();
        assert!(sk["text"]
            .as_str()
            .unwrap()
            .contains("overte.bridge_install"));
        assert!(s
            .execute("xrcraft.skill_read", &json!({ "name": "nope" }))
            .is_err());
    }

    #[test]
    fn token_is_persisted_across_loads() {
        let dir = std::env::temp_dir().join(format!("xrcraft-tok-{}", std::process::id()));
        let a = load_or_create_token(&dir);
        let b = load_or_create_token(&dir);
        assert_eq!(a, b);
        let _ = std::fs::remove_dir_all(dir);
    }
}
