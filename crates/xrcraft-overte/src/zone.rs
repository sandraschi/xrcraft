//! Zone entities: the sky and light of an area.

use crate::{merge_extra, rgb01, vec3};
use serde_json::{json, Map, Value};

/// What a zone should look like. Colors are 0.0-1.0 RGB.
#[derive(Debug, Clone)]
pub struct ZoneSpec {
    pub name: String,
    pub position: [f64; 3],
    pub dimensions: [f64; 3],
    /// Equirectangular panorama (2:1) or cube map. None: flat `skybox_color`.
    pub skybox_url: Option<String>,
    pub skybox_color: [f64; 3],
    pub key_light_color: [f64; 3],
    pub key_light_intensity: f64,
    /// From the sun toward the ground.
    pub key_light_direction: [f64; 3],
    /// None: inherit.
    pub ambient_intensity: Option<f64>,
    /// None: the skybox image when there is one.
    pub ambient_url: Option<String>,
    pub haze: bool,
    pub extra: Option<Value>,
}

impl Default for ZoneSpec {
    fn default() -> Self {
        Self {
            name: "Zone".into(),
            position: [0.0; 3],
            dimensions: [50.0; 3],
            skybox_url: None,
            skybox_color: [1.0; 3],
            key_light_color: [1.0; 3],
            key_light_intensity: 1.0,
            key_light_direction: [0.0, -1.0, 0.0],
            ambient_intensity: None,
            ambient_url: None,
            haze: false,
            extra: None,
        }
    }
}

/// Overte Zone entity properties for `spec`.
pub fn properties(spec: &ZoneSpec) -> Value {
    let mut skybox = Map::new();
    skybox.insert("color".into(), rgb01(spec.skybox_color));
    if let Some(url) = &spec.skybox_url {
        skybox.insert("url".into(), Value::String(url.clone()));
    }
    let mut props = Map::new();
    props.insert("type".into(), json!("Zone"));
    props.insert("name".into(), Value::String(spec.name.clone()));
    props.insert("position".into(), vec3(spec.position));
    props.insert("dimensions".into(), vec3(spec.dimensions));
    props.insert("shapeType".into(), json!("box"));
    props.insert("skyboxMode".into(), json!("enabled"));
    props.insert("skybox".into(), Value::Object(skybox));
    props.insert("keyLightMode".into(), json!("enabled"));
    props.insert(
        "keyLight".into(),
        json!({
            "color": rgb01(spec.key_light_color),
            "intensity": spec.key_light_intensity,
            "direction": vec3(spec.key_light_direction),
        }),
    );
    props.insert(
        "hazeMode".into(),
        json!(if spec.haze { "enabled" } else { "disabled" }),
    );
    let ambient_url = spec.ambient_url.as_ref().or(spec.skybox_url.as_ref());
    if spec.ambient_intensity.is_some() || ambient_url.is_some() {
        let mut ambient = Map::new();
        if let Some(i) = spec.ambient_intensity {
            ambient.insert("ambientIntensity".into(), Value::from(i));
        }
        if let Some(u) = ambient_url {
            ambient.insert("ambientURL".into(), Value::String(u.clone()));
        }
        props.insert("ambientLightMode".into(), json!("enabled"));
        props.insert("ambientLight".into(), Value::Object(ambient));
    } else {
        props.insert("ambientLightMode".into(), json!("inherit"));
    }
    merge_extra(&mut props, spec.extra.as_ref());
    Value::Object(props)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panorama_zone_lights_from_its_sky() {
        let p = properties(&ZoneSpec {
            position: [1.0, 2.0, 3.0],
            skybox_url: Some("http://x/pano.png".into()),
            haze: true,
            ..Default::default()
        });
        assert_eq!(p["type"], "Zone");
        assert_eq!(p["skybox"]["url"], "http://x/pano.png");
        assert_eq!(p["ambientLightMode"], "enabled");
        assert_eq!(p["ambientLight"]["ambientURL"], "http://x/pano.png");
        assert_eq!(p["hazeMode"], "enabled");
        assert_eq!(p["position"]["z"], 3.0);
    }

    #[test]
    fn flat_color_zone_inherits_ambient_and_extra_overrides() {
        let p = properties(&ZoneSpec {
            skybox_color: [0.0, 0.0, 0.5],
            extra: Some(json!({ "shapeType": "sphere" })),
            ..Default::default()
        });
        assert!(p["skybox"].get("url").is_none());
        assert_eq!(p["skybox"]["color"]["blue"], 128);
        assert_eq!(p["ambientLightMode"], "inherit");
        assert_eq!(p["shapeType"], "sphere");
    }
}
