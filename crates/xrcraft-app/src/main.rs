//! XRCraft desktop window (egui). Every button runs a bus command through
//! `Session::execute` on a worker thread, so the window keeps drawing while the domain-server
//! restarts to apply a change.
//!
//! Arguments: [--smoke] [--bridge-port N]

use eframe::egui;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use xrcraft_core::{catalog, data_dir, load_or_create_token, Config, Session, DEFAULT_BRIDGE_PORT};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Status,
    Zone,
    Nearby,
    Backups,
    Permissions,
    Resonite,
}

impl Page {
    const ALL: [Page; 6] = [
        Page::Status,
        Page::Zone,
        Page::Nearby,
        Page::Backups,
        Page::Permissions,
        Page::Resonite,
    ];
    fn label(self) -> &'static str {
        match self {
            Page::Status => "Status",
            Page::Zone => "Sky and light",
            Page::Nearby => "Find entities",
            Page::Backups => "Backups",
            Page::Permissions => "Permissions",
            Page::Resonite => "Resonite",
        }
    }
}

/// A command result coming back from a worker thread.
struct Done {
    id: String,
    result: Result<Value, String>,
}

struct App {
    session: Arc<Mutex<Session>>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    busy: Vec<String>,
    page: Page,
    dark: bool,
    log: Vec<(bool, String)>,
    bridge: Value,
    domain: Value,
    backups: Value,
    permissions: Value,
    nearby: Value,
    last_poll: Option<Instant>,
    // form state
    zone_pos: [f64; 3],
    zone_size: f64,
    zone_sky: String,
    zone_haze: bool,
    near_pos: [f64; 3],
    near_radius: f64,
    near_type: String,
    near_name: String,
    backup_name: String,
    confirm: Option<(String, Value, String)>,
    // Resonite page
    rs_status: Value,
    rs_root: Value,
    rs_port: String,
    rs_shape_box: bool,
    rs_pos: [f64; 3],
    rs_size: f64,
    rs_color: [f32; 3],
}

impl App {
    fn new(session: Session) -> Self {
        let (tx, rx) = channel();
        Self {
            session: Arc::new(Mutex::new(session)),
            tx,
            rx,
            busy: Vec::new(),
            page: Page::Status,
            dark: true,
            log: Vec::new(),
            bridge: Value::Null,
            domain: Value::Null,
            backups: Value::Null,
            permissions: Value::Null,
            nearby: Value::Null,
            last_poll: None,
            zone_pos: [0.0; 3],
            zone_size: 50.0,
            zone_sky: String::new(),
            zone_haze: false,
            near_pos: [0.0, 0.0, 0.0],
            near_radius: 20.0,
            near_type: String::new(),
            near_name: String::new(),
            backup_name: "before-edit".into(),
            confirm: None,
            rs_status: Value::Null,
            rs_root: Value::Null,
            rs_port: String::new(),
            rs_shape_box: true,
            rs_pos: [0.0, 1.0, 2.0],
            rs_size: 0.5,
            rs_color: [0.9, 0.5, 0.1],
        }
    }

    fn run(&mut self, id: &str, args: Value) {
        if self.busy.iter().any(|b| b == id) {
            return;
        }
        self.busy.push(id.to_string());
        let (session, tx, id) = (self.session.clone(), self.tx.clone(), id.to_string());
        std::thread::spawn(move || {
            let result = match session.lock() {
                Ok(mut s) => s.execute(&id, &args).map_err(|e| e.to_string()),
                Err(_) => Err("session lock poisoned".into()),
            };
            let _ = tx.send(Done { id, result });
        });
    }

    fn collect(&mut self) {
        while let Ok(done) = self.rx.try_recv() {
            self.busy.retain(|b| b != &done.id);
            match done.result {
                Ok(v) => {
                    match done.id.as_str() {
                        "overte.bridge_status" => self.bridge = v,
                        "overte.domain_status" => self.domain = v,
                        "overte.content_backups" => self.backups = v,
                        "overte.permissions" => self.permissions = v,
                        "overte.nearby" => self.nearby = v,
                        "resonite.status" => self.rs_status = v,
                        "resonite.slot_get" => self.rs_root = v,
                        "resonite.connect" => {
                            self.log
                                .push((true, format!("resonite.connect: {}", short(&v))));
                            self.run("resonite.status", json!({}));
                            self.run("resonite.slot_get", json!({ "depth": 1 }));
                        }
                        _ => {
                            self.log.push((true, format!("{}: {}", done.id, short(&v))));
                            // Refresh what the change affects.
                            match done.id.as_str() {
                                "overte.content_backup_create"
                                | "overte.content_backup_delete"
                                | "overte.content_backup_restore" => {
                                    self.run("overte.content_backups", json!({}))
                                }
                                "overte.permissions_set" => {
                                    self.run("overte.permissions", json!({}))
                                }
                                "resonite.shape_spawn" | "resonite.slot_remove" => {
                                    self.run("resonite.slot_get", json!({ "depth": 1 }))
                                }
                                _ => {}
                            }
                        }
                    }
                }
                Err(e) => {
                    if done.id == "overte.domain_status" {
                        self.domain = json!({ "error": e });
                    }
                    self.log.push((false, format!("{}: {e}", done.id)));
                }
            }
        }
        if self.log.len() > 200 {
            self.log.drain(..self.log.len() - 200);
        }
    }

    fn poll(&mut self) {
        let due = self
            .last_poll
            .is_none_or(|t| t.elapsed() > Duration::from_secs(3));
        if due {
            self.last_poll = Some(Instant::now());
            self.run("overte.bridge_status", json!({}));
        }
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 160 {
        format!("{}...", s.chars().take(160).collect::<String>())
    } else {
        s
    }
}

/// High-contrast visuals: near-black text on white, near-white on near-black.
fn visuals(dark: bool) -> egui::Visuals {
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.override_text_color = Some(if dark {
        egui::Color32::from_gray(240)
    } else {
        egui::Color32::from_gray(15)
    });
    if !dark {
        v.panel_fill = egui::Color32::WHITE;
        v.window_fill = egui::Color32::WHITE;
    }
    v
}

fn vec_edit(ui: &mut egui::Ui, v: &mut [f64; 3]) {
    for (axis, c) in ["x", "y", "z"].iter().zip(v.iter_mut()) {
        ui.label(*axis);
        ui.add(egui::DragValue::new(c).speed(0.1));
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.collect();
        self.poll();
        ctx.set_visuals(visuals(self.dark));
        // Ctrl + mouse wheel zoom (craft fleet rule); Ctrl+plus/minus/0 are egui's own.
        let wheel = ctx.input(|i| i.zoom_delta());
        if (wheel - 1.0).abs() > f32::EPSILON {
            ctx.set_zoom_factor((ctx.zoom_factor() * wheel).clamp(0.6, 2.5));
        }

        egui::Panel::top("top").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("XRCraft");
                ui.separator();
                let connected = self
                    .bridge
                    .get("connected")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let modes: Vec<String> = self.bridge["bridges"]
                    .as_object()
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                ui.label(if connected {
                    format!("Bridge connected: {}", modes.join(" + "))
                } else {
                    "No bridge connected".to_string()
                });
                if !self.busy.is_empty() {
                    ui.spinner();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(if self.dark {
                            "Light theme"
                        } else {
                            "Dark theme"
                        })
                        .clicked()
                    {
                        self.dark = !self.dark;
                    }
                });
            });
        });

        egui::Panel::left("pages").resizable(false).show(ui, |ui| {
            for p in Page::ALL {
                if ui.selectable_label(self.page == p, p.label()).clicked() {
                    self.page = p;
                    match p {
                        Page::Backups => self.run("overte.content_backups", json!({})),
                        Page::Permissions => self.run("overte.permissions", json!({})),
                        Page::Status => self.run("overte.domain_status", json!({})),
                        Page::Resonite => self.run("resonite.status", json!({})),
                        _ => {}
                    }
                }
            }
        });

        egui::Panel::bottom("log")
            .resizable(true)
            .default_size(110.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for (ok, line) in &self.log {
                            let text = egui::RichText::new(line);
                            ui.label(if *ok {
                                text
                            } else {
                                text.color(egui::Color32::from_rgb(220, 50, 40))
                            });
                        }
                    });
            });

        egui::CentralPanel::default().show(ui, |ui| match self.page {
            Page::Status => self.page_status(ui),
            Page::Zone => self.page_zone(ui),
            Page::Nearby => self.page_nearby(ui),
            Page::Backups => self.page_backups(ui),
            Page::Permissions => self.page_permissions(ui),
            Page::Resonite => self.page_resonite(ui),
        });

        if let Some((title, _, ref detail)) = self.confirm.clone() {
            egui::Window::new(title.clone())
                .collapsible(false)
                .resizable(false)
                .show(&ctx, |ui| {
                    ui.label(detail);
                    ui.horizontal(|ui| {
                        if ui.button("Do it").clicked() {
                            if let Some((_, args, _)) = self.confirm.take() {
                                let id = if title.starts_with("Restore") {
                                    "overte.content_backup_restore"
                                } else {
                                    "overte.permissions_set"
                                };
                                self.run(id, args);
                            }
                        }
                        if ui.button("Cancel").clicked() {
                            self.confirm = None;
                        }
                    });
                });
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

impl App {
    fn page_status(&mut self, ui: &mut egui::Ui) {
        ui.heading("Domain and bridge");
        if ui.button("Refresh").clicked() {
            self.run("overte.domain_status", json!({}));
            self.run("overte.bridge_status", json!({}));
        }
        ui.add_space(6.0);
        match self.domain.get("error").and_then(Value::as_str) {
            Some(e) => {
                ui.label(
                    egui::RichText::new(format!("Domain-server: {e}"))
                        .color(egui::Color32::from_rgb(220, 50, 40)),
                );
            }
            None => {
                let n = self
                    .domain
                    .get("node_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                ui.label(format!("Domain-server nodes: {n}"));
            }
        }
        ui.label(format!(
            "Bridge URL: {}",
            self.bridge
                .get("script_url")
                .and_then(Value::as_str)
                .unwrap_or("(hub not running)")
        ));
        if let Some(e) = self.bridge.get("error").and_then(Value::as_str) {
            ui.label(egui::RichText::new(e).color(egui::Color32::from_rgb(220, 50, 40)));
        }
        ui.add_space(6.0);
        if ui
            .button("Install bridge on the domain (headless)")
            .clicked()
        {
            self.run("overte.bridge_install", json!({}));
        }
        ui.label(
            "The domain restarts to apply it; the headless bridge connects within about a minute.",
        );
    }

    fn page_zone(&mut self, ui: &mut egui::Ui) {
        ui.heading("Sky and light (Zone)");
        ui.horizontal(|ui| {
            ui.label("Center");
            vec_edit(ui, &mut self.zone_pos);
        });
        ui.horizontal(|ui| {
            ui.label("Size (m)");
            ui.add(egui::DragValue::new(&mut self.zone_size).range(1.0..=10000.0));
        });
        ui.horizontal(|ui| {
            ui.label("Skybox image URL");
            ui.text_edit_singleline(&mut self.zone_sky);
        });
        ui.checkbox(&mut self.zone_haze, "Haze");
        if ui.button("Create zone").clicked() {
            let mut args = json!({
                "position": self.zone_pos,
                "dimensions": [self.zone_size, self.zone_size, self.zone_size],
                "haze": self.zone_haze,
            });
            if !self.zone_sky.trim().is_empty() {
                args["skybox_url"] = Value::String(self.zone_sky.trim().to_string());
            }
            self.run("overte.zone_spawn", args);
        }
    }

    fn page_nearby(&mut self, ui: &mut egui::Ui) {
        ui.heading("Find entities");
        ui.horizontal(|ui| {
            ui.label("Center");
            vec_edit(ui, &mut self.near_pos);
            ui.label("Radius");
            ui.add(egui::DragValue::new(&mut self.near_radius).range(0.5..=5000.0));
        });
        ui.horizontal(|ui| {
            ui.label("Type");
            ui.text_edit_singleline(&mut self.near_type);
            ui.label("Name contains");
            ui.text_edit_singleline(&mut self.near_name);
        });
        if ui.button("Search").clicked() {
            let mut args = json!({ "position": self.near_pos, "radius": self.near_radius });
            if !self.near_type.trim().is_empty() {
                args["entity_type"] = Value::String(self.near_type.trim().into());
            }
            if !self.near_name.trim().is_empty() {
                args["name_contains"] = Value::String(self.near_name.trim().into());
            }
            self.run("overte.nearby", args);
        }
        let mut delete: Option<String> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("nearby").striped(true).show(ui, |ui| {
                ui.strong("Name");
                ui.strong("Type");
                ui.strong("Id");
                ui.label("");
                ui.end_row();
                for it in self.nearby["items"].as_array().cloned().unwrap_or_default() {
                    ui.label(it["name"].as_str().unwrap_or(""));
                    ui.label(it["type"].as_str().unwrap_or(""));
                    let id = it["id"].as_str().unwrap_or("").to_string();
                    ui.monospace(&id);
                    if ui.button("Delete").clicked() {
                        delete = Some(id);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(id) = delete {
            self.run("overte.entity_delete", json!({ "entity_id": id }));
        }
    }

    fn page_backups(&mut self, ui: &mut egui::Ui) {
        ui.heading("Content backups (the domain's own archives)");
        ui.horizontal(|ui| {
            ui.label("Name");
            ui.text_edit_singleline(&mut self.backup_name);
            if ui.button("Back up now").clicked() {
                self.run(
                    "overte.content_backup_create",
                    json!({ "name": self.backup_name.trim() }),
                );
            }
            if ui.button("Refresh").clicked() {
                self.run("overte.content_backups", json!({}));
            }
        });
        let mut action: Option<(bool, String)> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("backups").striped(true).show(ui, |ui| {
                ui.strong("Backup");
                ui.strong("Kind");
                ui.strong("State");
                ui.label("");
                ui.end_row();
                for b in self.backups["backups"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                {
                    let id = b["id"].as_str().unwrap_or("").to_string();
                    let corrupted = b["isCorrupted"].as_bool().unwrap_or(false);
                    ui.monospace(&id);
                    ui.label(if b["isManualBackup"].as_bool().unwrap_or(false) {
                        "manual"
                    } else {
                        "automatic"
                    });
                    ui.label(if corrupted { "corrupted" } else { "ok" });
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!corrupted, egui::Button::new("Restore..."))
                            .clicked()
                        {
                            action = Some((true, id.clone()));
                        }
                        if ui.button("Delete").clicked() {
                            action = Some((false, id.clone()));
                        }
                    });
                    ui.end_row();
                }
            });
        });
        match action {
            Some((true, id)) => {
                self.confirm = Some((
                    "Restore backup".into(),
                    json!({ "backup_id": id, "confirm": true }),
                    format!("Replace the domain's current content with {id}? Everything built since is lost."),
                ))
            }
            Some((false, id)) => self.run("overte.content_backup_delete", json!({ "backup_id": id })),
            None => {}
        }
    }

    fn page_permissions(&mut self, ui: &mut egui::Ui) {
        ui.heading("Who may do what (standard ranks)");
        if ui.button("Refresh").clicked() {
            self.run("overte.permissions", json!({}));
        }
        let Some(ranks) = self.permissions["standard"].as_object().cloned() else {
            ui.label("Not loaded (is the domain-server running?)");
            return;
        };
        let flags = [
            "id_can_connect",
            "id_can_rez",
            "id_can_rez_tmp",
            "id_can_write_to_asset_server",
            "id_can_kick",
            "id_can_replace_content",
        ];
        let mut change: Option<(String, String, bool)> = None;
        egui::Grid::new("perms").striped(true).show(ui, |ui| {
            ui.strong("Rank");
            for f in flags {
                ui.strong(f.trim_start_matches("id_can_").replace('_', " "));
            }
            ui.end_row();
            for (rank, vals) in &ranks {
                ui.label(rank);
                for f in flags {
                    let mut on = vals[f].as_bool().unwrap_or(false);
                    if ui.checkbox(&mut on, "").changed() {
                        change = Some((rank.clone(), f.to_string(), on));
                    }
                }
                ui.end_row();
            }
        });
        if let Some((rank, flag, on)) = change {
            let open = on && (rank == "anonymous" || rank == "logged-in");
            let args = json!({ "rank": rank, "permissions": { flag.clone(): on } });
            if open {
                self.confirm = Some((
                    "Open the domain".into(),
                    args,
                    format!(
                        "Allow {flag} for {rank}? That opens the domain to people you do not know."
                    ),
                ));
            } else {
                self.run("overte.permissions_set", args);
            }
        }
    }
}

impl App {
    fn page_resonite(&mut self, ui: &mut egui::Ui) {
        ui.heading("Resonite (ResoniteLink)");
        ui.label("In Resonite: host a world, then Session > Enable ResoniteLink.");
        ui.horizontal(|ui| {
            if ui.button("Find and connect").clicked() {
                self.run("resonite.connect", json!({}));
            }
            ui.label("or port");
            ui.add(egui::TextEdit::singleline(&mut self.rs_port).desired_width(70.0));
            if ui.button("Connect").clicked() {
                match self.rs_port.trim().parse::<u16>() {
                    Ok(p) => self.run("resonite.connect", json!({ "port": p })),
                    Err(_) => self.log.push((false, "port must be a number".into())),
                }
            }
        });
        if self.rs_status["connected"] == true {
            let s = &self.rs_status["session"];
            ui.label(format!(
                "Connected on port {} - Resonite {}, ResoniteLink {}",
                self.rs_status["port"],
                s["resoniteVersion"].as_str().unwrap_or("?"),
                s["resoniteLinkVersion"].as_str().unwrap_or("?")
            ));
        } else {
            ui.label("Not connected (finding a session listens for about 12 seconds).");
        }
        ui.separator();
        ui.strong("Add a shape");
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.rs_shape_box, true, "Box");
            ui.radio_value(&mut self.rs_shape_box, false, "Sphere");
            ui.label(if self.rs_shape_box { "Size" } else { "Radius" });
            ui.add(
                egui::DragValue::new(&mut self.rs_size)
                    .speed(0.05)
                    .range(0.01..=100.0),
            );
            ui.color_edit_button_rgb(&mut self.rs_color);
        });
        ui.horizontal(|ui| {
            ui.label("Position");
            vec_edit(ui, &mut self.rs_pos);
        });
        if ui.button("Add").clicked() {
            let c = self.rs_color;
            let mut args = json!({ "position": self.rs_pos, "color": [c[0], c[1], c[2]] });
            if self.rs_shape_box {
                args["shape"] = json!("box");
                args["size"] = json!([self.rs_size, self.rs_size, self.rs_size]);
            } else {
                args["shape"] = json!("sphere");
                args["radius"] = json!(self.rs_size);
            }
            self.run("resonite.shape_spawn", args);
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("World root");
            if ui.button("Refresh").clicked() {
                self.run("resonite.slot_get", json!({ "depth": 1 }));
            }
        });
        let mut remove: Option<String> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for child in self.rs_root["slot"]["children"]
                .as_array()
                .cloned()
                .unwrap_or_default()
            {
                let id = child["id"].as_str().unwrap_or("").to_string();
                let name = child["name"]["value"]
                    .as_str()
                    .unwrap_or("(unnamed)")
                    .to_string();
                ui.horizontal(|ui| {
                    ui.label(&name);
                    ui.monospace(&id);
                    if ui.small_button("Remove").clicked() {
                        remove = Some(id.clone());
                    }
                });
            }
        });
        if let Some(id) = remove {
            self.run("resonite.slot_remove", json!({ "slot_id": id }));
        }
    }
}

/// `--smoke`: prove the binary starts and its parts are wired, without a window.
fn smoke() -> bool {
    let mut s = Session::new(Config {
        bridge_bind: Some(SocketAddr::from(([127, 0, 0, 1], 0))),
        token: "smoke".into(),
        ..Default::default()
    });
    let health = s.execute("craft.health", &json!({}));
    let ok = health.as_ref().is_ok_and(|h| h["ok"] == true) && catalog().len() >= 19;
    eprintln!(
        "xrcraft --smoke: {} ({} commands)",
        if ok { "ok" } else { "FAILED" },
        catalog().len()
    );
    ok
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--smoke") {
        std::process::exit(i32::from(!smoke()));
    }
    let port = args
        .iter()
        .position(|a| a == "--bridge-port")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse().ok())
        .unwrap_or(DEFAULT_BRIDGE_PORT);
    let session = Session::new(Config {
        bridge_bind: Some(SocketAddr::from(([127, 0, 0, 1], port))),
        token: load_or_create_token(&data_dir()),
        ..Default::default()
    });
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("XRCraft")
            .with_inner_size([1000.0, 680.0]),
        ..Default::default()
    };
    eframe::run_native(
        "XRCraft",
        options,
        Box::new(|_cc| Ok(Box::new(App::new(session)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_theme_text_is_dark_and_dark_theme_text_is_light() {
        let light = visuals(false).override_text_color.unwrap();
        let dark = visuals(true).override_text_color.unwrap();
        assert!(light.r() < 40 && light.g() < 40 && light.b() < 40);
        assert!(dark.r() > 200 && dark.g() > 200 && dark.b() > 200);
    }

    #[test]
    fn smoke_passes() {
        assert!(smoke());
    }
}
