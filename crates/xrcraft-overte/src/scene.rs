//! Scene import planning: order entities parents-first and prepare their properties.
//!
//! Input is a list of entity property objects, or an Overte export (`{"Entities": [...]}`).
//! `id`/`parentID` pairs inside the set are remapped to the new entities at creation time;
//! `offset` shifts world `position` values, parent-relative `localPosition` stays as it is.

use crate::{OverteError, Result};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

/// Properties Overte reports but does not accept (or should not copy) on creation.
const READ_ONLY: [&str; 18] = [
    "id",
    "created",
    "age",
    "ageAsText",
    "lastEdited",
    "lastEditedBy",
    "clientOnly",
    "avatarEntity",
    "localEntity",
    "entityHostType",
    "owningAvatarID",
    "queryAACube",
    "boundingBox",
    "naturalDimensions",
    "naturalPosition",
    "renderInfo",
    "cloneOriginID",
    "simulationOwner",
];

/// One entity to create, in creation order.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    /// Its `id` in the source scene, if it had one.
    pub old_id: Option<String>,
    /// The source `id` of its parent when that parent is in the same scene.
    pub parent_in_scene: Option<String>,
    /// Properties to send (without `parentID` when `parent_in_scene` is set).
    pub props: Map<String, Value>,
}

/// Fetch a scene document over http(s). Other schemes are refused; replies over 16 MiB fail.
pub fn fetch(url: &str) -> Result<Value> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(OverteError::Invalid("scene url must be http(s)".into()));
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| OverteError::Unreachable(format!("{url} ({e})")))?;
    let status = resp.status().as_u16();
    if status >= 400 {
        return Err(OverteError::Http(format!("GET {url}: HTTP {status}")));
    }
    let text = resp
        .body_mut()
        .with_config()
        .limit(16 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| OverteError::Http(format!("GET {url}: {e}")))?;
    serde_json::from_str(&text).map_err(|e| OverteError::Invalid(format!("{url}: not JSON: {e}")))
}

/// The entity list of a scene document: a plain array or an export's `Entities`.
pub fn entities_of(doc: &Value) -> Result<Vec<Value>> {
    let list = match doc {
        Value::Array(a) => a,
        Value::Object(o) => o.get("Entities").and_then(Value::as_array).ok_or_else(|| {
            OverteError::Invalid("scene JSON must be a list or {\"Entities\": [...]}".into())
        })?,
        _ => {
            return Err(OverteError::Invalid(
                "scene JSON must be a list or an object".into(),
            ))
        }
    };
    Ok(list.clone())
}

fn id_of(e: &Value) -> Option<String> {
    e.get("id").and_then(Value::as_str).map(str::to_string)
}

pub fn plan(
    entities: &[Value],
    offset: [f64; 3],
    name_prefix: Option<&str>,
) -> Result<Vec<Planned>> {
    if entities.is_empty() {
        return Err(OverteError::Invalid("scene is empty".into()));
    }
    let by_id: HashMap<String, &Value> = entities
        .iter()
        .filter_map(|e| id_of(e).map(|id| (id, e)))
        .collect();

    // Depth-first, parents before children; cycles are an error.
    let mut order: Vec<&Value> = Vec::with_capacity(entities.len());
    let mut done: HashSet<String> = HashSet::new();
    for e in entities {
        let mut chain: Vec<&Value> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut cur = Some(e);
        while let Some(node) = cur {
            match id_of(node) {
                Some(id) if done.contains(&id) => break,
                Some(id) if !seen.insert(id.clone()) => {
                    return Err(OverteError::Invalid(format!("parent cycle at entity {id}")));
                }
                _ => {}
            }
            chain.push(node);
            cur = node
                .get("parentID")
                .and_then(Value::as_str)
                .filter(|p| Some(*p) != id_of(node).as_deref())
                .and_then(|p| by_id.get(p).copied());
        }
        for node in chain.into_iter().rev() {
            match id_of(node) {
                Some(id) if done.contains(&id) => {}
                Some(id) => {
                    done.insert(id);
                    order.push(node);
                }
                None => order.push(node),
            }
        }
    }

    let mut plan = Vec::with_capacity(order.len());
    for e in order {
        let Value::Object(src) = e else {
            return Err(OverteError::Invalid(
                "every scene entity must be an object".into(),
            ));
        };
        let mut props: Map<String, Value> = src
            .iter()
            .filter(|(k, _)| !READ_ONLY.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let parent_in_scene = src
            .get("parentID")
            .and_then(Value::as_str)
            .filter(|p| by_id.contains_key(*p))
            .map(str::to_string);
        if parent_in_scene.is_some() {
            props.remove("parentID");
            if props.contains_key("localPosition") {
                props.remove("position");
            }
        }
        if let Some(Value::Object(pos)) = props.get_mut("position") {
            for (axis, d) in ["x", "y", "z"].iter().zip(offset) {
                let v = pos.get(*axis).and_then(Value::as_f64).unwrap_or(0.0);
                pos.insert((*axis).to_string(), Value::from(v + d));
            }
        }
        if let Some(prefix) = name_prefix {
            let name = props
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            props.insert("name".into(), Value::String(format!("{prefix}{name}")));
        }
        if props
            .get("type")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        {
            return Err(OverteError::Invalid(format!(
                "entity {} has no type",
                id_of(e).unwrap_or_else(|| "(unnamed)".into())
            )));
        }
        plan.push(Planned {
            old_id: id_of(e),
            parent_in_scene,
            props,
        });
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parents_first_offset_world_positions_keep_local() {
        let ents = vec![
            json!({ "id": "c", "parentID": "p", "type": "Box", "name": "child",
                    "localPosition": { "x": 1, "y": 0, "z": 0 }, "position": { "x": 9, "y": 9, "z": 9 }, "created": 1 }),
            json!({ "id": "p", "type": "Box", "name": "parent", "position": { "x": 0, "y": 0, "z": 0 } }),
            json!({ "type": "Sphere", "name": "loose", "parentID": "{avatar}", "position": { "x": 5, "y": 0, "z": 0 } }),
        ];
        let p = plan(&ents, [10.0, 0.0, 0.0], Some("imp-")).unwrap();
        let names: Vec<&str> = p
            .iter()
            .map(|e| e.props["name"].as_str().unwrap())
            .collect();
        let pos = |n: &str| names.iter().position(|x| *x == n).unwrap();
        assert!(pos("imp-parent") < pos("imp-child"));
        let child = &p[pos("imp-child")];
        assert_eq!(child.parent_in_scene.as_deref(), Some("p"));
        assert!(!child.props.contains_key("position"));
        assert!(!child.props.contains_key("parentID"));
        assert!(!child.props.contains_key("created"));
        assert_eq!(child.props["localPosition"]["x"], 1);
        let parent = &p[pos("imp-parent")];
        assert_eq!(parent.props["position"]["x"], 10.0);
        let loose = &p[pos("imp-loose")];
        assert_eq!(loose.props["parentID"], "{avatar}");
        assert_eq!(loose.props["position"]["x"], 15.0);
    }

    #[test]
    fn cycles_missing_types_and_empty_scenes_are_rejected() {
        let cyc = vec![
            json!({ "id": "a", "parentID": "b", "type": "Box" }),
            json!({ "id": "b", "parentID": "a", "type": "Box" }),
        ];
        assert!(plan(&cyc, [0.0; 3], None).is_err());
        assert!(plan(&[json!({ "name": "x" })], [0.0; 3], None).is_err());
        assert!(plan(&[], [0.0; 3], None).is_err());
    }

    #[test]
    fn fetch_reads_json_over_http_and_refuses_other_schemes() {
        use crate::domain::fake::{start, State};
        use std::sync::{Arc, Mutex};
        let base = start(Arc::new(Mutex::new(State::default())));
        let doc = fetch(&format!("{base}/public/scene.json")).unwrap();
        let p = plan(&entities_of(&doc).unwrap(), [0.0; 3], None).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].parent_in_scene.as_deref(), Some("a"));
        // HTTP errors are errors, not empty scenes.
        let err = fetch(&format!("{base}/nodes.json"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("401"), "{err}");
        assert!(fetch("file:///etc/passwd").is_err());
        assert!(fetch("ftp://x/y.json").is_err());
    }

    #[test]
    fn deep_hierarchy_is_ordered_and_export_documents_are_read() {
        let doc = json!({ "Entities": [
            json!({ "id": "g", "parentID": "c", "type": "Box" }),
            json!({ "id": "c", "parentID": "r", "type": "Box" }),
            json!({ "id": "r", "type": "Box" }),
        ] });
        let ents = entities_of(&doc).unwrap();
        let p = plan(&ents, [0.0; 3], None).unwrap();
        let ids: Vec<&str> = p.iter().map(|e| e.old_id.as_deref().unwrap()).collect();
        assert_eq!(ids, vec!["r", "c", "g"]);
        assert!(entities_of(&json!("nope")).is_err());
    }
}
