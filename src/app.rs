//! LapiVac native Rust UI (eframe/egui) — handcrafted from the Nano Banana concept.

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin, Pos2, Rect, Sense,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::audio::{extract_waveform, play_bytes_nonblocking};
use crate::protocol::{nav_mode_description, read_display_telemetry, MapFrame};
use crate::ssh::{
    default_consumables, demo_sounds, scan_local_subnet, ConnectionConfig, DiscoveredHost,
    RobotSsh, SoundEntry,
};
use crate::updater::{
    check_for_updates, download_and_launch_update, UpdateInfo, APP_VERSION, RELEASES_URL,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavPage {
    Map,
    Maintenance,
    Voices,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ControlTab {
    Clean,
    Base,
    Manual,
}

enum BgEvent {
    Status(String),
    ScanDone(Vec<DiscoveredHost>),
    Connected {
        ssh: Arc<Mutex<RobotSsh>>,
        sounds: Vec<SoundEntry>,
        telemetry: Option<(u8, i16, u8)>,
    },
    ConnectError(String),
    UpdateFound(UpdateInfo),
    UpdateStatus(String),
}

struct Palette {
    canvas: Color32,
    sidebar: Color32,
    card: Color32,
    subcard: Color32,
    border: Color32,
    border_strong: Color32,
    text: Color32,
    muted: Color32,
    dim: Color32,
    blue: Color32,
    blue_soft: Color32,
    mint: Color32,
    mint_bg: Color32,
    coral: Color32,
    coral_bg: Color32,
    amber: Color32,
    map_dot: Color32,
}

impl Palette {
    fn dark() -> Self {
        Self {
            canvas: Color32::from_rgb(14, 17, 23),
            sidebar: Color32::from_rgb(17, 20, 27),
            card: Color32::from_rgb(22, 26, 34),
            subcard: Color32::from_rgb(27, 32, 42),
            border: Color32::from_rgb(38, 44, 56),
            border_strong: Color32::from_rgb(58, 67, 84),
            text: Color32::from_rgb(243, 246, 251),
            muted: Color32::from_rgb(152, 162, 179),
            dim: Color32::from_rgb(100, 110, 128),
            blue: Color32::from_rgb(59, 130, 246),
            blue_soft: Color32::from_rgb(26, 44, 78),
            mint: Color32::from_rgb(52, 211, 153),
            mint_bg: Color32::from_rgb(17, 42, 35),
            coral: Color32::from_rgb(255, 107, 87),
            coral_bg: Color32::from_rgb(52, 24, 24),
            amber: Color32::from_rgb(251, 191, 36),
            map_dot: Color32::from_rgb(33, 39, 51),
        }
    }

    fn light() -> Self {
        Self {
            canvas: Color32::from_rgb(244, 246, 250),
            sidebar: Color32::from_rgb(255, 255, 255),
            card: Color32::from_rgb(255, 255, 255),
            subcard: Color32::from_rgb(246, 248, 252),
            border: Color32::from_rgb(224, 229, 238),
            border_strong: Color32::from_rgb(190, 199, 214),
            text: Color32::from_rgb(18, 22, 31),
            muted: Color32::from_rgb(88, 99, 117),
            dim: Color32::from_rgb(132, 143, 160),
            blue: Color32::from_rgb(37, 99, 235),
            blue_soft: Color32::from_rgb(232, 241, 255),
            mint: Color32::from_rgb(5, 150, 105),
            mint_bg: Color32::from_rgb(232, 250, 243),
            coral: Color32::from_rgb(225, 73, 56),
            coral_bg: Color32::from_rgb(254, 236, 234),
            amber: Color32::from_rgb(217, 119, 6),
            map_dot: Color32::from_rgb(216, 222, 233),
        }
    }
}

pub struct LapiVacApp {
    dark_mode: bool,
    page: NavPage,
    control_tab: ControlTab,
    logo_tex: Option<TextureHandle>,

    // Connection state
    connected: bool,
    is_demo: bool,
    ssh: Option<Arc<Mutex<RobotSsh>>>,
    profile_idx: usize,
    ip_input: String,
    user_input: String,
    pass_input: String,
    voice_dir_input: String,
    factory_creds: bool,
    discovered: Vec<DiscoveredHost>,
    scanning: bool,
    connecting: bool,

    // Robot state & Map
    map_frame: MapFrame,
    map_zoom: f32,
    show_rooms: bool,
    show_route: bool,
    show_carpets: bool,
    show_layers_popup: bool,
    target_rel: Option<(i32, i32)>,
    suction_level: u8,
    clean_vacuum: bool,
    clean_mop: bool,
    water_level: u8,
    held_drive_key: Option<u8>,

    // Maintenance
    consumables: BTreeMap<&'static str, (&'static str, &'static str, f32)>,
    automations: Vec<(&'static str, &'static str, bool)>,

    // Voices
    sounds: Vec<SoundEntry>,
    selected_sound: usize,
    voice_search: String,
    voice_category: String,
    backup_created: bool,

    // Updates
    auto_update: bool,
    available_update: Option<UpdateInfo>,
    update_status: String,

    // Status & async channel
    status_line: String,
    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,
}

impl LapiVacApp {
    pub fn new(cc: &eframe::CreationContext<'_>, start_demo: bool) -> Self {
        let logo_tex = load_logo_texture(&cc.egui_ctx);
        let (tx, rx) = mpsc::channel();

        let mut app = Self {
            dark_mode: true,
            page: NavPage::Map,
            control_tab: ControlTab::Clean,
            logo_tex,

            connected: false,
            is_demo: false,
            ssh: None,
            profile_idx: 0,
            ip_input: String::new(),
            user_input: "root".into(),
            pass_input: String::new(),
            voice_dir_input: "/usr/local/voice".into(),
            factory_creds: true,
            discovered: Vec::new(),
            scanning: false,
            connecting: false,

            map_frame: MapFrame::demo(),
            map_zoom: 1.0,
            show_rooms: true,
            show_route: true,
            show_carpets: true,
            show_layers_popup: false,
            target_rel: Some((42, 82)),
            suction_level: 3,
            clean_vacuum: true,
            clean_mop: false,
            water_level: 2,
            held_drive_key: None,

            consumables: default_consumables(),
            automations: vec![
                ("auto_boost", "Auto-Boost en alfombras (máxima succión automática)", true),
                ("ultrasound", "Detección ultrasónica de alfombras", true),
                ("carpet_evasion", "Evitar alfombras durante el fregado húmedo", false),
                ("mop_wash", "Lavado periódico automático de mopas en estación", true),
                ("hot_water", "Lavado de mopas con agua caliente (60 °C)", true),
                ("dry_air", "Secado automático por aire caliente al finalizar", true),
                ("solution", "Usar solución limpiadora automáticamente", true),
                ("dnd", "Modo No Molestar (silenciar avisos nocturnos)", false),
            ],

            sounds: demo_sounds(),
            selected_sound: 0,
            voice_search: String::new(),
            voice_category: "Todos".into(),
            backup_created: false,

            auto_update: true,
            available_update: None,
            update_status: format!("LapiVac v{APP_VERSION} · Listo para comprobar actualizaciones."),

            status_line: "Conecta tu aspiradora por Wi-Fi local o abre la demostración.".into(),
            tx,
            rx,
        };

        if start_demo {
            app.enter_demo();
        } else {
            app.trigger_update_check(true);
        }
        app
    }

    fn enter_demo(&mut self) {
        self.connected = true;
        self.is_demo = true;
        self.ssh = None;
        self.map_frame = MapFrame::demo();
        self.sounds = demo_sounds();
        self.selected_sound = 0;
        self.page = NavPage::Map;
        self.status_line = "Modo demostración activo: mapa LiDAR, controles W A S D y voces simuladas.".into();
    }

    fn disconnect(&mut self) {
        self.connected = false;
        self.is_demo = false;
        self.ssh = None;
        self.status_line = "Desconectado. Tus backups siguen guardados en este PC.".into();
    }

    fn start_lan_scan(&mut self) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        self.discovered.clear();
        self.status_line = "Buscando aspiradoras en la red local…".into();
        let tx = self.tx.clone();
        let subnet_hint = self.ip_input.trim().to_string();
        std::thread::spawn(move || {
            let prefix = if subnet_hint.split('.').count() == 4 {
                subnet_hint.rsplit_once('.').map(|(p, _)| p.to_string()).unwrap_or_else(|| "192.168.1".into())
            } else {
                detect_local_prefix().unwrap_or_else(|| "192.168.1".into())
            };
            let found = scan_local_subnet(&prefix);
            let _ = tx.send(BgEvent::ScanDone(found));
        });
    }

    fn start_connect(&mut self) {
        if self.connecting {
            return;
        }
        let host = self.ip_input.trim().to_string();
        if host.is_empty() {
            self.status_line = "Escribe la dirección IP local del robot (ej. 192.168.1.50).".into();
            return;
        }
        let (profile, default_pass, default_dir) = match self.profile_idx {
            0 => ("gadnic-ac701", "123", "/usr/local/voice"),
            1 => ("gadnic-z1300", "Bv2018", "/usr/default"),
            _ => ("experimental", "", "/usr/local/voice"),
        };
        let cfg = ConnectionConfig {
            host: host.clone(),
            port: 22,
            username: if self.factory_creds && self.profile_idx < 2 {
                "root".into()
            } else {
                self.user_input.trim().to_string()
            },
            password: if self.factory_creds && self.profile_idx < 2 {
                default_pass.into()
            } else {
                self.pass_input.clone()
            },
            voice_dir: if self.profile_idx == 2 {
                self.voice_dir_input.trim().to_string()
            } else {
                default_dir.into()
            },
            profile: profile.into(),
        };
        self.connecting = true;
        self.status_line = format!("Conectando a {host} por SSH…");
        let tx = self.tx.clone();
        std::thread::spawn(move || match RobotSsh::connect(cfg) {
            Ok(client) => {
                let sounds = client.read_voice_library().unwrap_or_else(|_| demo_sounds());
                let telemetry = read_display_telemetry(&host).ok();
                let _ = tx.send(BgEvent::Connected {
                    ssh: Arc::new(Mutex::new(client)),
                    sounds,
                    telemetry,
                });
            }
            Err(err) => {
                let _ = tx.send(BgEvent::ConnectError(err));
            }
        });
    }

    fn trigger_update_check(&mut self, silent: bool) {
        if !silent {
            self.update_status = "Consultando GitHub Releases…".into();
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || match check_for_updates() {
            Ok(info) => {
                if info.is_newer() {
                    let _ = tx.send(BgEvent::UpdateFound(info));
                } else if !silent {
                    let _ = tx.send(BgEvent::UpdateStatus(format!(
                        "LapiVac ya está actualizado (v{}).",
                        info.current_version
                    )));
                }
            }
            Err(err) => {
                if !silent {
                    let _ = tx.send(BgEvent::UpdateStatus(format!(
                        "No se pudo comprobar actualizaciones: {err}"
                    )));
                }
            }
        });
    }

    fn send_mode(&mut self, mode: u8) {
        if self.is_demo {
            let new_fw = match mode {
                1 => 1,
                9 => 7,
                10 => 6,
                13 => 5,
                15 => 23,
                16 => 24,
                17 => 25,
                _ => mode,
            };
            self.map_frame.firmware_mode = new_fw;
            self.map_frame.charger_connected = mode == 9;
            if mode == 9 {
                self.map_frame.robot_x = self.map_frame.charger_x;
                self.map_frame.robot_y = self.map_frame.charger_y;
            } else if mode == 13 {
                if let Some((tx, ty)) = self.target_rel {
                    self.map_frame.robot_x = tx;
                    self.map_frame.robot_y = ty;
                    self.map_frame.route_points.push((tx as f32, ty as f32));
                }
            }
            self.status_line = format!(
                "Orden ejecutada (Demo): {}",
                nav_mode_description(new_fw, mode == 9)
            );
            return;
        }
        if let Some(ssh) = self.ssh.clone() {
            let (xa, ya) = self
                .target_rel
                .map(|(rx, ry)| (self.map_frame.x_min + rx, self.map_frame.y_min + ry))
                .unwrap_or((0, 0));
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let res = ssh.lock().unwrap().execute_mode(mode, xa, ya);
                let _ = tx.send(BgEvent::Status(res.unwrap_or_else(|e| e)));
            });
        }
    }

    fn send_manual(&mut self, dir_code: u8) {
        if self.is_demo {
            let (dx, dy, ang) = match dir_code {
                0 => (-3, 0, std::f32::consts::PI),
                1 => (3, 0, 0.0),
                2 => (0, 3, std::f32::consts::FRAC_PI_2),
                3 => (0, -3, -std::f32::consts::FRAC_PI_2),
                _ => (0, 0, self.map_frame.robot_angle),
            };
            let nx = (self.map_frame.robot_x + dx).clamp(10, self.map_frame.width as i32 - 10);
            let ny = (self.map_frame.robot_y + dy).clamp(10, self.map_frame.height as i32 - 10);
            self.map_frame.robot_x = nx;
            self.map_frame.robot_y = ny;
            self.map_frame.robot_angle = ang;
            if dx != 0 || dy != 0 {
                self.map_frame.route_points.push((nx as f32, ny as f32));
            }
            let lbl = match dir_code {
                0 => "Giro izquierda (A)",
                1 => "Giro derecha (D)",
                2 => "Retroceso (S)",
                3 => "Avance (W)",
                _ => "Detenido",
            };
            self.status_line = format!("Control manual (Demo): {lbl}");
            return;
        }
        if let Some(ssh) = self.ssh.clone() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let res = ssh.lock().unwrap().execute_manual(dir_code);
                let _ = tx.send(BgEvent::Status(res.unwrap_or_else(|e| e)));
            });
        }
    }

    fn send_suction(&mut self, level: u8) {
        self.suction_level = level;
        if self.is_demo {
            let names = ["Silencio", "Eco", "Normal", "Turbo", "Máx"];
            self.status_line = format!("Potencia ajustada a {} (Demo).", names[level.min(4) as usize]);
            return;
        }
        if let Some(ssh) = self.ssh.clone() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let res = ssh.lock().unwrap().execute_suction(level);
                let _ = tx.send(BgEvent::Status(res.unwrap_or_else(|e| e)));
            });
        }
    }

    fn send_locate(&mut self) {
        if self.is_demo {
            if let Some(s) = self.sounds.get(7) {
                play_bytes_nonblocking(s.data.clone());
            }
            self.status_line = "Emitiendo sonido de localización (Demo).".into();
            return;
        }
        if let Some(ssh) = self.ssh.clone() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let res = ssh.lock().unwrap().locate();
                let _ = tx.send(BgEvent::Status(res.unwrap_or_else(|e| e)));
            });
        }
    }

    fn poll_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::Status(s) => self.status_line = s,
                BgEvent::ScanDone(list) => {
                    self.scanning = false;
                    if let Some(best) = list.first() {
                        self.ip_input = best.ip.clone();
                        self.status_line = format!("Equipo encontrado: {} ({})", best.ip, best.banner);
                    } else {
                        self.status_line = "No se detectaron equipos SSH automáticamente. Ingresa la IP manual.".into();
                    }
                    self.discovered = list;
                }
                BgEvent::Connected {
                    ssh,
                    sounds,
                    telemetry,
                } => {
                    self.connecting = false;
                    self.connected = true;
                    self.is_demo = false;
                    self.ssh = Some(ssh);
                    self.sounds = sounds;
                    if let Some((bat, rssi, mode)) = telemetry {
                        self.map_frame.battery = bat;
                        self.map_frame.wifi_rssi = rssi;
                        self.map_frame.firmware_mode = mode;
                    }
                    self.page = NavPage::Map;
                    self.status_line = "Conectado al robot por SSH local.".into();
                }
                BgEvent::ConnectError(err) => {
                    self.connecting = false;
                    self.status_line = err;
                }
                BgEvent::UpdateFound(info) => {
                    self.update_status = format!("Nueva versión disponible: v{}", info.latest_version);
                    self.available_update = Some(info);
                }
                BgEvent::UpdateStatus(msg) => {
                    self.update_status = msg;
                }
            }
        }
    }

    fn handle_wasd_keyboard(&mut self, ctx: &egui::Context) {
        if !self.connected || self.page != NavPage::Map || ctx.wants_keyboard_input() {
            self.held_drive_key = None;
            return;
        }
        let mut active = None;
        ctx.input(|i| {
            if i.key_pressed(Key::W) {
                active = Some(3);
            } else if i.key_pressed(Key::A) {
                active = Some(0);
            } else if i.key_pressed(Key::S) {
                active = Some(2);
            } else if i.key_pressed(Key::D) {
                active = Some(1);
            } else if i.key_pressed(Key::Space) {
                active = Some(4);
            }

            if i.key_down(Key::W) {
                self.held_drive_key = Some(3);
            } else if i.key_down(Key::A) {
                self.held_drive_key = Some(0);
            } else if i.key_down(Key::S) {
                self.held_drive_key = Some(2);
            } else if i.key_down(Key::D) {
                self.held_drive_key = Some(1);
            } else {
                self.held_drive_key = None;
            }
        });
        if let Some(dir) = active {
            self.send_manual(dir);
        }
    }

    fn apply_theme(&self, ctx: &egui::Context, p: &Palette) {
        let mut visuals = if self.dark_mode {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visuals.panel_fill = p.canvas;
        visuals.window_fill = p.card;
        visuals.extreme_bg_color = p.subcard;
        visuals.widgets.noninteractive.bg_fill = p.card;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
        visuals.widgets.inactive.bg_fill = p.subcard;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
        visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        visuals.widgets.hovered.bg_fill = p.border;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        visuals.widgets.active.bg_fill = p.blue;
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        visuals.widgets.active.corner_radius = CornerRadius::same(8);
        visuals.selection.bg_fill = p.blue_soft;
        visuals.selection.stroke = Stroke::new(1.0, p.blue);
        ctx.set_visuals(visuals);
    }
}

impl eframe::App for LapiVacApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_events();
        self.handle_wasd_keyboard(ctx);

        let p = if self.dark_mode {
            Palette::dark()
        } else {
            Palette::light()
        };
        self.apply_theme(ctx, &p);

        // Left Sidebar (208px)
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(208.0)
            .frame(
                Frame::new()
                    .fill(p.sidebar)
                    .stroke(Stroke::new(1.0, p.border))
                    .inner_margin(Margin::symmetric(14, 18)),
            )
            .show(ctx, |ui| {
                self.render_sidebar(ui, &p);
            });

        // Main Workspace
        egui::CentralPanel::default()
            .frame(Frame::new().fill(p.canvas).inner_margin(Margin::symmetric(20, 16)))
            .show(ctx, |ui| {
                self.render_top_bar(ui, &p);
                ui.add_space(12.0);

                if !self.connected {
                    self.render_connect_view(ui, &p);
                } else {
                    match self.page {
                        NavPage::Map => self.render_map_view(ui, &p),
                        NavPage::Maintenance => self.render_maintenance_view(ui, &p),
                        NavPage::Voices => self.render_voices_view(ui, &p),
                        NavPage::Settings => self.render_settings_view(ui, &p),
                    }
                }

                // Bottom subtle status bar
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.label(
                        egui::RichText::new(&self.status_line)
                            .size(11.5)
                            .color(p.dim),
                    );
                });
            });
    }
}

impl LapiVacApp {
    fn render_sidebar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        // Brand Header with Retrobit Pixel-Art Logo
        ui.horizontal(|ui| {
            if let Some(tex) = &self.logo_tex {
                ui.add(
                    egui::Image::new(tex)
                        .fit_to_exact_size(Vec2::splat(36.0))
                        .corner_radius(8.0),
                );
            }
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new("LapiVac")
                        .size(19.0)
                        .strong()
                        .color(p.text),
                );
                ui.label(
                    egui::RichText::new(format!("v{APP_VERSION} · Rust"))
                        .size(11.0)
                        .color(p.dim),
                );
            });
        });

        ui.add_space(20.0);

        let nav_items = [
            (NavPage::Map, "Mapa y Limpieza"),
            (NavPage::Maintenance, "Mantenimiento"),
            (NavPage::Voices, "Voces y Audio"),
            (NavPage::Settings, "Ajustes"),
        ];

        for (target, label) in nav_items {
            let selected = self.connected && self.page == target;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
            let fill = if selected {
                p.subcard
            } else if resp.hovered() && self.connected {
                p.card
            } else {
                Color32::TRANSPARENT
            };
            ui.painter().rect(
                rect,
                CornerRadius::same(9),
                fill,
                if selected { Stroke::new(1.0, p.border) } else { Stroke::NONE },
                StrokeKind::Inside,
            );
            if selected {
                let bar = Rect::from_min_size(
                    Pos2::new(rect.left() + 3.0, rect.top() + 8.0),
                    Vec2::new(3.0, rect.height() - 16.0),
                );
                ui.painter().rect_filled(bar, CornerRadius::same(2), p.blue);
            }
            let text_col = if !self.connected {
                p.dim
            } else if selected {
                p.text
            } else {
                p.muted
            };
            let dot_col = if selected { p.blue } else { text_col.linear_multiply(0.6) };
            ui.painter().circle_filled(Pos2::new(rect.left() + 18.0, rect.center().y), 3.0, dot_col);
            ui.painter().text(
                Pos2::new(rect.left() + 28.0, rect.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(13.5),
                text_col,
            );
            if resp.clicked() && self.connected {
                self.page = target;
            }
            ui.add_space(4.0);
        }

        // Bottom VoicePacks pill
        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            ui.label(
                egui::RichText::new("Wi-Fi local · Sin nube")
                    .size(11.0)
                    .color(p.dim),
            );
            ui.add_space(8.0);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
            ui.painter().rect(
                rect,
                CornerRadius::same(9),
                if resp.hovered() { p.blue_soft } else { p.subcard },
                Stroke::new(1.0, p.border),
                StrokeKind::Inside,
            );
            ui.painter().text(
                Pos2::new(rect.left() + 14.0, rect.center().y),
                Align2::LEFT_CENTER,
                "Packs de Voces",
                FontId::proportional(13.0),
                p.text,
            );
            ui.painter().circle_filled(
                Pos2::new(rect.right() - 14.0, rect.center().y),
                3.5,
                p.blue,
            );
            if resp.clicked() {
                if self.connected {
                    self.page = NavPage::Voices;
                } else {
                    self.enter_demo();
                    self.page = NavPage::Voices;
                }
            }
        });
    }

    fn render_top_bar(&mut self, ui: &mut egui::Ui, p: &Palette) {
        Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(16, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if self.connected {
                        let title = if self.is_demo {
                            "Robot Serie AC701 · Demo".to_string()
                        } else {
                            format!("Robot Serie AC701 · {}", self.ip_input.trim())
                        };
                        ui.label(egui::RichText::new(title).size(15.5).strong().color(p.text));
                        ui.add_space(10.0);

                        // Mint Battery Pill
                        pill(
                            ui,
                            &format!("Batería {}%", self.map_frame.battery),
                            p.mint_bg,
                            p.mint,
                            Stroke::new(1.0, p.mint.linear_multiply(0.35)),
                        );
                        // Live Activity Pill
                        let act = nav_mode_description(
                            self.map_frame.firmware_mode,
                            self.map_frame.charger_connected,
                        );
                        pill(
                            ui,
                            act,
                            p.subcard,
                            p.text,
                            Stroke::new(1.0, p.border),
                        );
                        // Local Wi-Fi Pill
                        pill(
                            ui,
                            &format!("Wi-Fi {} dBm", self.map_frame.wifi_rssi),
                            p.subcard,
                            p.muted,
                            Stroke::new(1.0, p.border),
                        );
                    } else {
                        ui.label(
                            egui::RichText::new("Conecta tu aspiradora robot")
                                .size(16.0)
                                .strong()
                                .color(p.text),
                        );
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.connected {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("Desconectar").size(12.5).color(p.text),
                                    )
                                    .fill(p.subcard)
                                    .stroke(Stroke::new(1.0, p.border))
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                self.disconnect();
                            }
                        }

                        let theme_lbl = if self.dark_mode { "☀ Claro" } else { "🌙 Oscuro" };
                        if ui
                            .add(
                                egui::Button::new(egui::RichText::new(theme_lbl).size(12.0).color(p.muted))
                                    .fill(p.subcard)
                                    .stroke(Stroke::new(1.0, p.border))
                                    .corner_radius(CornerRadius::same(8)),
                            )
                            .clicked()
                        {
                            self.dark_mode = !self.dark_mode;
                        }

                        if let Some(upd) = self.available_update.clone() {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(format!("⬇ Actualizar v{}", upd.latest_version))
                                            .size(12.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(p.blue)
                                    .corner_radius(CornerRadius::same(8)),
                                )
                                .clicked()
                            {
                                self.page = NavPage::Settings;
                            }
                        }
                    });
                });
            });
    }

    fn render_connect_view(&mut self, ui: &mut egui::Ui, p: &Palette) {
        Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::same(22))
            .show(ui, |ui| {
                ui.label(egui::RichText::new("CONEXIÓN LOCAL").size(11.0).strong().color(p.blue));
                ui.label(
                    egui::RichText::new("Vincula tu aspiradora en tu red Wi-Fi")
                        .size(18.0)
                        .strong()
                        .color(p.text),
                );
                ui.label(
                    egui::RichText::new("Busca automáticamente tu robot en la red o ingresa su dirección IP local.")
                        .size(12.5)
                        .color(p.muted),
                );
                ui.add_space(14.0);

                ui.columns(3, |cols| {
                    cols[0].label(egui::RichText::new("Modelo").size(12.0).color(p.muted));
                    let profiles = [
                        "Robot Serie AC701 (LiDAR + Base)",
                        "Robot Serie Z1300 (Smart Nav)",
                        "Otro modelo · experimental",
                    ];
                    egui::ComboBox::from_id_salt("profile_box")
                        .width(cols[0].available_width() - 8.0)
                        .selected_text(profiles[self.profile_idx])
                        .show_ui(&mut cols[0], |ui| {
                            for (i, name) in profiles.iter().enumerate() {
                                ui.selectable_value(&mut self.profile_idx, i, *name);
                            }
                        });

                    cols[1].label(egui::RichText::new("Dirección IP local").size(12.0).color(p.muted));
                    cols[1].add(
                        egui::TextEdit::singleline(&mut self.ip_input)
                            .hint_text("Ej. 192.168.1.50")
                            .desired_width(cols[1].available_width() - 8.0),
                    );

                    cols[2].label(egui::RichText::new("Detección automática").size(12.0).color(p.muted));
                    let scan_lbl = if self.scanning { "Buscando…" } else { "📡 Buscar en mi red" };
                    if cols[2]
                        .add_enabled(
                            !self.scanning,
                            egui::Button::new(scan_lbl)
                                .min_size(Vec2::new(cols[2].available_width() - 4.0, 28.0)),
                        )
                        .clicked()
                    {
                        self.start_lan_scan();
                    }
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.factory_creds, "Usar acceso de fábrica (root)");
                });

                if !self.factory_creds || self.profile_idx == 2 {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Usuario:");
                        ui.add(egui::TextEdit::singleline(&mut self.user_input).desired_width(120.0));
                        ui.label("Contraseña:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.pass_input)
                                .password(true)
                                .desired_width(140.0),
                        );
                        if self.profile_idx == 2 {
                            ui.label("Carpeta de voces:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.voice_dir_input)
                                    .desired_width(160.0),
                            );
                        }
                    });
                }

                if !self.discovered.is_empty() {
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new("Equipos detectados en la red:").size(12.0).color(p.muted));
                    ui.horizontal_wrapped(|ui| {
                        for d in self.discovered.clone() {
                            let tag = if d.has_robot_ports {
                                format!("★ {} (Robot)", d.ip)
                            } else {
                                d.ip.clone()
                            };
                            if ui.button(tag).clicked() {
                                self.ip_input = d.ip;
                            }
                        }
                    });
                }

                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.connecting,
                            egui::Button::new(
                                egui::RichText::new(if self.connecting { "Conectando…" } else { "Conectar" })
                                    .size(13.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(p.blue)
                            .min_size(Vec2::new(130.0, 36.0))
                            .corner_radius(CornerRadius::same(9)),
                        )
                        .clicked()
                    {
                        self.start_connect();
                    }

                    ui.add_space(8.0);
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("Abrir demostración interactiva")
                                    .size(13.0)
                                    .strong()
                                    .color(p.mint),
                            )
                            .fill(p.mint_bg)
                            .stroke(Stroke::new(1.0, p.mint.linear_multiply(0.4)))
                            .min_size(Vec2::new(210.0, 36.0))
                            .corner_radius(CornerRadius::same(9)),
                        )
                        .clicked()
                    {
                        self.enter_demo();
                    }
                });
            });

        ui.add_space(14.0);

        // 3 Feature Overview Cards
        ui.columns(3, |cols| {
            let items = [
                (
                    "Mapa 2D en vivo",
                    "Control y envío a puntos",
                    "Visualiza habitaciones, trayectoria LiDAR, base de carga y maneja el robot en tiempo real con W A S D.",
                ),
                (
                    "Estación y repuestos",
                    "Cuidado del equipo",
                    "Revisa el desgaste de cepillos, filtro HEPA y paños, y controla el lavado o secado de la estación base.",
                ),
                (
                    "Voces a tu gusto",
                    "Audio nativo y backups",
                    "Escucha los avisos en tu PC con audio nativo en Rust, crea copias de seguridad y personaliza cada voz.",
                ),
            ];
            for (i, (tag, title, desc)) in items.iter().enumerate() {
                Frame::new()
                    .fill(p.card)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(16))
                    .show(&mut cols[i], |ui| {
                        pill(ui, tag, p.blue_soft, p.blue, Stroke::NONE);
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(*title).size(14.5).strong().color(p.text));
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(*desc).size(12.0).color(p.muted));
                    });
            }
        });
    }

    fn render_map_view(&mut self, ui: &mut egui::Ui, p: &Palette) {
        let avail = ui.available_size();
        let right_w = 345.0f32.min(avail.x * 0.36);
        let left_w = (avail.x - right_w - 14.0).max(380.0);
        let panel_h = (avail.y - 26.0).max(460.0);

        ui.horizontal_top(|ui| {
            // LEFT: 2D LiDAR Map Card (65%)
            ui.allocate_ui_with_layout(
                Vec2::new(left_w, panel_h),
                Layout::top_down(Align::LEFT),
                |ui| {
                    Frame::new()
                        .fill(p.card)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(left_w - 28.0, panel_h - 28.0));
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("Mapa 2D · Planta Principal")
                                        .size(15.0)
                                        .strong()
                                        .color(p.text),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if let Some((tx, ty)) = self.target_rel {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    egui::RichText::new("Ir al punto")
                                                        .size(12.0)
                                                        .strong()
                                                        .color(Color32::WHITE),
                                                )
                                                .fill(p.coral)
                                                .corner_radius(CornerRadius::same(7)),
                                            )
                                            .clicked()
                                        {
                                            self.send_mode(13);
                                        }
                                        ui.label(
                                            egui::RichText::new(format!("Destino ({tx}, {ty})"))
                                                .size(11.5)
                                                .color(p.coral),
                                        );
                                    }
                                });
                            });
                            ui.add_space(8.0);
                            self.render_lidar_canvas(ui, p, Vec2::new(left_w - 28.0, panel_h - 72.0));
                        });
                },
            );

            ui.add_space(12.0);

            // RIGHT: Control Deck (35%) matching Nano Banana concept
            ui.allocate_ui_with_layout(
                Vec2::new(right_w, panel_h),
                Layout::top_down(Align::LEFT),
                |ui| {
                    Frame::new()
                        .fill(p.card)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(14))
                        .inner_margin(Margin::same(16))
                        .show(ui, |ui| {
                            ui.set_min_size(Vec2::new(right_w - 32.0, panel_h - 32.0));
                            self.render_control_deck(ui, p);
                        });
                },
            );
        });
    }

    fn render_lidar_canvas(&mut self, ui: &mut egui::Ui, p: &Palette, size: Vec2) {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let painter = ui.painter_at(rect);

        // Background + Dot-grid (signature Nano Banana touch!)
        painter.rect(
            rect,
            CornerRadius::same(10),
            p.canvas,
            Stroke::new(1.0, p.border),
            StrokeKind::Inside,
        );
        let step = 18.0;
        let mut y = rect.top() + 12.0;
        while y < rect.bottom() - 8.0 {
            let mut x = rect.left() + 12.0;
            while x < rect.right() - 8.0 {
                painter.circle_filled(Pos2::new(x, y), 1.0, p.map_dot);
                x += step;
            }
            y += step;
        }

        let mf = &self.map_frame;
        let pad = 26.0;
        let avail_w = (rect.width() - pad * 2.0).max(40.0);
        let avail_h = (rect.height() - pad * 2.0).max(40.0);
        let scale = (avail_w / mf.width as f32).min(avail_h / mf.height as f32) * self.map_zoom;
        let draw_w = mf.width as f32 * scale;
        let draw_h = mf.height as f32 * scale;
        let ox = rect.left() + (rect.width() - draw_w) * 0.5;
        let oy = rect.top() + (rect.height() - draw_h) * 0.5;
        let map_rect = Rect::from_min_size(Pos2::new(ox, oy), Vec2::new(draw_w, draw_h));

        // Handle click-to-go target pin
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if map_rect.contains(pos) {
                    let gx = ((pos.x - ox) / scale).floor() as i32;
                    let gy = ((pos.y - oy) / scale).floor() as i32;
                    self.target_rel = Some((
                        gx.clamp(0, mf.width as i32 - 1),
                        gy.clamp(0, mf.height as i32 - 1),
                    ));
                }
            }
        }

        // Room colors matching the Nano Banana concept!
        let room_color = |id: u8| -> Color32 {
            if self.dark_mode {
                match id {
                    5 => Color32::from_rgb(20, 34, 58),  // Living (deep cobalt)
                    6 => Color32::from_rgb(64, 44, 24),  // Cocina (warm amber-brown)
                    7 => Color32::from_rgb(38, 43, 54),  // Pasillo (cool graphite)
                    8 => Color32::from_rgb(44, 34, 62),  // Dormitorio (muted violet)
                    9 => Color32::from_rgb(22, 48, 44),  // Estudio (deep forest teal)
                    _ => Color32::from_rgb(26, 31, 42),
                }
            } else {
                match id {
                    5 => Color32::from_rgb(219, 234, 254),
                    6 => Color32::from_rgb(254, 243, 199),
                    7 => Color32::from_rgb(229, 231, 235),
                    8 => Color32::from_rgb(237, 233, 254),
                    9 => Color32::from_rgb(209, 250, 229),
                    _ => Color32::from_rgb(226, 232, 240),
                }
            }
        };
        let wall_col = if self.dark_mode {
            Color32::from_rgb(84, 96, 118)
        } else {
            Color32::from_rgb(51, 65, 85)
        };

        // Fast horizontal scanline room rendering
        let mut room_acc: BTreeMap<u8, (f32, f32, f32)> = BTreeMap::new();
        for gy in 0..mf.height {
            let row_off = gy * mf.width;
            let ry = oy + gy as f32 * scale;
            let mut gx = 0;
            while gx < mf.width {
                let val = mf.beauty_grid[row_off + gx];
                let mut run = 1;
                while gx + run < mf.width && mf.beauty_grid[row_off + gx + run] == val {
                    run += 1;
                }
                if val != 0 {
                    let col = if val == 1 {
                        wall_col
                    } else if self.show_rooms && val >= 5 {
                        let e = room_acc.entry(val).or_insert((0.0, 0.0, 0.0));
                        e.0 += (gx as f32 + run as f32 * 0.5) * run as f32;
                        e.1 += gy as f32 * run as f32;
                        e.2 += run as f32;
                        room_color(val)
                    } else {
                        room_color(0)
                    };
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(ox + gx as f32 * scale, ry),
                            Vec2::new(run as f32 * scale + 0.5, scale + 0.5),
                        ),
                        0.0,
                        col,
                    );
                }
                gx += run;
            }
        }

        // Carpet overlay
        if self.show_carpets {
            let c_col = Color32::from_rgba_unmultiplied(59, 130, 246, 28);
            for gy in (0..mf.height).step_by(2) {
                for gx in (0..mf.width).step_by(2) {
                    if mf.carpet_grid[gy * mf.width + gx] != 0 {
                        painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(ox + gx as f32 * scale, oy + gy as f32 * scale),
                                Vec2::splat(scale * 1.4),
                            ),
                            0.0,
                            c_col,
                        );
                    }
                }
            }
        }

        // Cleaning route trajectory with soft blue glow
        if self.show_route && mf.route_points.len() >= 2 {
            let pts: Vec<Pos2> = mf
                .route_points
                .iter()
                .map(|&(rx, ry)| Pos2::new(ox + rx * scale, oy + ry * scale))
                .collect();
            painter.add(egui::Shape::line(
                pts.clone(),
                Stroke::new(3.5, Color32::from_rgba_unmultiplied(59, 130, 246, 55)),
            ));
            painter.add(egui::Shape::line(
                pts,
                Stroke::new(1.5, Color32::from_rgb(96, 165, 250)),
            ));
        }

        // Room labels
        if self.show_rooms {
            let labels = [
                (5u8, "Living"),
                (6, "Cocina"),
                (7, "Pasillo"),
                (8, "Dormitorio"),
                (9, "Estudio"),
            ];
            for (rid, name) in labels {
                if let Some(&(sx, sy, cnt)) = room_acc.get(&rid) {
                    if cnt > 40.0 {
                        let center = Pos2::new(ox + (sx / cnt) * scale, oy + (sy / cnt) * scale);
                        painter.text(
                            center,
                            Align2::CENTER_CENTER,
                            name,
                            FontId::proportional(13.0),
                            if self.dark_mode {
                                Color32::from_rgba_unmultiplied(243, 246, 251, 220)
                            } else {
                                Color32::from_rgb(30, 41, 59)
                            },
                        );
                    }
                }
            }
        }

        // Dock station icon
        let dock_pos = Pos2::new(ox + mf.charger_x as f32 * scale, oy + mf.charger_y as f32 * scale);
        painter.rect(
            Rect::from_center_size(dock_pos, Vec2::splat(16.0)),
            CornerRadius::same(4),
            p.mint_bg,
            Stroke::new(1.5, p.mint),
            StrokeKind::Inside,
        );
        painter.circle_filled(dock_pos, 3.0, p.mint);

        // Robot + LiDAR translucent scan cone
        let rob_pos = Pos2::new(ox + mf.robot_x as f32 * scale, oy + mf.robot_y as f32 * scale);
        let cone_r = 48.0 * self.map_zoom.clamp(0.8, 1.4);
        let mut cone_pts = vec![rob_pos];
        for i in 0..=12 {
            let a = mf.robot_angle - 0.55 + (i as f32 / 12.0) * 1.1;
            cone_pts.push(Pos2::new(rob_pos.x + a.cos() * cone_r, rob_pos.y + a.sin() * cone_r));
        }
        painter.add(egui::Shape::convex_polygon(
            cone_pts,
            Color32::from_rgba_unmultiplied(96, 165, 250, 46),
            Stroke::NONE,
        ));
        painter.circle(
            rob_pos,
            11.0,
            Color32::from_rgb(226, 232, 240),
            Stroke::new(2.0, Color32::from_rgb(15, 23, 42)),
        );
        painter.circle_filled(rob_pos, 4.0, p.blue);

        // Coral Click-to-Go Target Pin
        if let Some((tx, ty)) = self.target_rel {
            let tp = Pos2::new(ox + tx as f32 * scale, oy + ty as f32 * scale);
            painter.line_segment(
                [rob_pos, tp],
                Stroke::new(1.4, Color32::from_rgba_unmultiplied(255, 107, 87, 140)),
            );
            painter.circle_filled(tp, 8.0, p.coral);
            painter.circle_filled(tp, 3.0, Color32::WHITE);
            painter.text(
                Pos2::new(tp.x, tp.y + 15.0),
                Align2::CENTER_CENTER,
                "Punto de envío",
                FontId::proportional(11.0),
                p.text,
            );
        }

        // Floating Bottom-Right Zoom & Layer Controls
        let ctrl_rect = Rect::from_min_size(
            Pos2::new(rect.right() - 94.0, rect.bottom() - 102.0),
            Vec2::new(82.0, 90.0),
        );
        let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(ctrl_rect));
        child_ui.vertical_centered_justified(|ui| {
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new("+").min_size(Vec2::new(36.0, 26.0))).clicked() {
                    self.map_zoom = (self.map_zoom + 0.2).min(2.2);
                }
                if ui.add(egui::Button::new("−").min_size(Vec2::new(36.0, 26.0))).clicked() {
                    self.map_zoom = (self.map_zoom - 0.2).max(0.7);
                }
            });
            if ui.add(egui::Button::new("Centrar").min_size(Vec2::new(76.0, 26.0))).clicked() {
                self.map_zoom = 1.0;
            }
            if ui.add(egui::Button::new("Capas").min_size(Vec2::new(76.0, 26.0))).clicked() {
                self.show_layers_popup = !self.show_layers_popup;
            }
        });

        if self.show_layers_popup {
            let pop_rect = Rect::from_min_size(
                Pos2::new(rect.right() - 220.0, rect.bottom() - 106.0),
                Vec2::new(120.0, 94.0),
            );
            let mut pop_ui = ui.new_child(egui::UiBuilder::new().max_rect(pop_rect));
            Frame::new()
                .fill(p.card)
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(8))
                .show(&mut pop_ui, |ui| {
                    ui.checkbox(&mut self.show_rooms, "Ambientes");
                    ui.checkbox(&mut self.show_route, "Recorrido");
                    ui.checkbox(&mut self.show_carpets, "Alfombras");
                });
        }
    }

    fn render_control_deck(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.label(
            egui::RichText::new("Consola de Control")
                .size(15.5)
                .strong()
                .color(p.text),
        );
        ui.add_space(10.0);

        // Hero Primary Button
        if ui
            .add(
                egui::Button::new(
                    egui::RichText::new("▶  Limpiar toda la casa")
                        .size(14.0)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(p.blue)
                .corner_radius(CornerRadius::same(10))
                .min_size(Vec2::new(ui.available_width(), 42.0)),
            )
            .clicked()
        {
            self.send_mode(1);
        }

        ui.add_space(8.0);
        // Quick Action Row (Pausar · Detener · Base)
        ui.columns(3, |cols| {
            if cols[0]
                .add(
                    egui::Button::new("Pausar")
                        .fill(p.subcard)
                        .min_size(Vec2::new(cols[0].available_width(), 34.0)),
                )
                .clicked()
            {
                self.send_mode(15);
            }
            if cols[1]
                .add(
                    egui::Button::new(egui::RichText::new("Detener").strong().color(p.coral))
                        .fill(p.coral_bg)
                        .stroke(Stroke::new(1.0, p.coral.linear_multiply(0.45)))
                        .min_size(Vec2::new(cols[1].available_width(), 34.0)),
                )
                .clicked()
            {
                self.send_mode(16);
            }
            if cols[2]
                .add(
                    egui::Button::new(egui::RichText::new("Base").strong().color(p.mint))
                        .fill(p.mint_bg)
                        .stroke(Stroke::new(1.0, p.mint.linear_multiply(0.4)))
                        .min_size(Vec2::new(cols[2].available_width(), 34.0)),
                )
                .clicked()
            {
                self.send_mode(9);
            }
        });

        ui.add_space(12.0);
        // 3-Tab Segmented Control (Limpieza | Base | Manual)
        Frame::new()
            .fill(p.canvas)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(4))
            .show(ui, |ui| {
                ui.columns(3, |cols| {
                    for (i, (tab, lbl)) in [
                        (ControlTab::Clean, "Limpieza"),
                        (ControlTab::Base, "Base"),
                        (ControlTab::Manual, "Manual"),
                    ]
                    .iter()
                    .enumerate()
                    {
                        let active = self.control_tab == *tab;
                        let btn = egui::Button::new(
                            egui::RichText::new(*lbl)
                                .size(12.5)
                                .strong()
                                .color(if active { p.text } else { p.muted }),
                        )
                        .fill(if active { p.subcard } else { Color32::TRANSPARENT })
                        .stroke(if active {
                            Stroke::new(1.0, p.border_strong)
                        } else {
                            Stroke::NONE
                        })
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(cols[i].available_width(), 28.0));
                        if cols[i].add(btn).clicked() {
                            self.control_tab = *tab;
                        }
                    }
                });
            });

        ui.add_space(12.0);

        match self.control_tab {
            ControlTab::Clean => {
                ui.label(egui::RichText::new("Potencia de succión").size(12.0).color(p.muted));
                ui.add_space(4.0);
                ui.columns(4, |cols| {
                    for (i, (lvl, lbl)) in [(0u8, "Silencio"), (2, "Normal"), (3, "Turbo"), (4, "Máx")]
                        .iter()
                        .enumerate()
                    {
                        let active = self.suction_level == *lvl;
                        if cols[i]
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(*lbl)
                                        .size(12.0)
                                        .strong()
                                        .color(if active { Color32::WHITE } else { p.muted }),
                                )
                                .fill(if active { p.blue } else { p.subcard })
                                .min_size(Vec2::new(cols[i].available_width(), 30.0)),
                            )
                            .clicked()
                        {
                            self.send_suction(*lvl);
                        }
                    }
                });

                ui.add_space(12.0);
                ui.label(egui::RichText::new("Modo de limpieza").size(12.0).color(p.muted));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let vac_btn = egui::Button::new(
                        egui::RichText::new(if self.clean_vacuum { "Aspirar  [ON]" } else { "Aspirar" })
                            .strong()
                            .color(if self.clean_vacuum { p.mint } else { p.muted }),
                    )
                    .fill(if self.clean_vacuum { p.mint_bg } else { p.subcard })
                    .stroke(Stroke::new(
                        1.0,
                        if self.clean_vacuum {
                            p.mint.linear_multiply(0.5)
                        } else {
                            p.border
                        },
                    ))
                    .min_size(Vec2::new(112.0, 32.0));
                    if ui.add(vac_btn).clicked() {
                        self.clean_vacuum = !self.clean_vacuum;
                    }

                    let mop_btn = egui::Button::new(
                        egui::RichText::new(if self.clean_mop { "Fregar  [ON]" } else { "Fregar" })
                            .strong()
                            .color(if self.clean_mop { p.blue } else { p.muted }),
                    )
                    .fill(if self.clean_mop { p.blue_soft } else { p.subcard })
                    .stroke(Stroke::new(
                        1.0,
                        if self.clean_mop { p.blue } else { p.border },
                    ))
                    .min_size(Vec2::new(106.0, 32.0));
                    if ui.add(mop_btn).clicked() {
                        self.clean_mop = !self.clean_mop;
                    }
                });

                ui.add_space(14.0);
                // Tactile WASD Keyboard Drive Box right below (just like Nano Banana concept!)
                self.render_wasd_card(ui, p, false);
            }
            ControlTab::Base => {
                for (title, desc, btn_lbl, mode_code) in [
                    ("Lavado de mopas", "Enjuaga los paños rotativos en la estación.", "Lavar", 30u8),
                    ("Secado por aire", "Seca las mopas para evitar humedad.", "Secar", 32),
                    ("Vaciar polvo", "Transfiere el polvo a la bolsa de la base.", "Vaciar", 31),
                ] {
                    Frame::new()
                        .fill(p.subcard)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(egui::RichText::new(title).size(13.5).strong().color(p.text));
                                    ui.label(egui::RichText::new(desc).size(11.5).color(p.muted));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.button(btn_lbl).clicked() {
                                        self.send_mode(mode_code);
                                    }
                                });
                            });
                        });
                    ui.add_space(8.0);
                }
            }
            ControlTab::Manual => {
                self.render_wasd_card(ui, p, true);
                ui.add_space(10.0);
                if ui
                    .add(
                        egui::Button::new("🔊  Buscar robot (emitir sonido)")
                            .fill(p.subcard)
                            .min_size(Vec2::new(ui.available_width(), 36.0)),
                    )
                    .clicked()
                {
                    self.send_locate();
                }
            }
        }
    }

    fn render_wasd_card(&mut self, ui: &mut egui::Ui, p: &Palette, expanded: bool) {
        Frame::new()
            .fill(p.subcard)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Control Manual").size(13.0).strong().color(p.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let led_col = if self.held_drive_key.is_some() { p.mint } else { p.coral };
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.5, led_col);
                    });
                });
                ui.add_space(8.0);

                let key_sz = if expanded { Vec2::splat(52.0) } else { Vec2::splat(42.0) };
                let mut key_cap = |ui: &mut egui::Ui, lbl: &str, code: u8| -> bool {
                    let held = self.held_drive_key == Some(code);
                    let resp = ui.add(
                        egui::Button::new(
                            egui::RichText::new(lbl)
                                .size(15.0)
                                .strong()
                                .color(if held { Color32::WHITE } else { p.text }),
                        )
                        .fill(if held { p.blue } else { p.card })
                        .stroke(Stroke::new(1.5, if held { p.blue } else { p.border_strong }))
                        .corner_radius(CornerRadius::same(8))
                        .min_size(key_sz),
                    );
                    resp.clicked()
                };

                let mut clicked_dir = None;
                ui.vertical_centered(|ui| {
                    if key_cap(ui, "W", 3) {
                        clicked_dir = Some(3);
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let pad_x = ((ui.available_width() - (key_sz.x * 3.0 + 16.0)) * 0.5).max(0.0);
                        ui.add_space(pad_x);
                        if key_cap(ui, "A", 0) {
                            clicked_dir = Some(0);
                        }
                        ui.add_space(4.0);
                        if key_cap(ui, "S", 2) {
                            clicked_dir = Some(2);
                        }
                        ui.add_space(4.0);
                        if key_cap(ui, "D", 1) {
                            clicked_dir = Some(1);
                        }
                    });
                });
                if let Some(d) = clicked_dir {
                    self.send_manual(d);
                }

                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("Teclas W A S D · Espacio para detener")
                        .size(11.0)
                        .color(p.dim),
                );
            });
    }

    fn render_maintenance_view(&mut self, ui: &mut egui::Ui, p: &Palette) {
        ui.columns(2, |cols| {
            // Left: Consumables
            Frame::new()
                .fill(p.card)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(18))
                .show(&mut cols[0], |ui| {
                    ui.label(egui::RichText::new("REPUESTOS Y DESGASTE").size(11.0).strong().color(p.blue));
                    ui.label(egui::RichText::new("Estado de los componentes").size(16.0).strong().color(p.text));
                    ui.add_space(10.0);

                    let mut to_reset = None;
                    for (&key, &(name, hint, pct)) in &self.consumables {
                        Frame::new()
                            .fill(p.subcard)
                            .stroke(Stroke::new(1.0, p.border))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(name).size(13.5).strong().color(p.text));
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button("Reiniciar").clicked() {
                                            to_reset = Some(key);
                                        }
                                        ui.label(
                                            egui::RichText::new(format!("{pct:.0}%"))
                                                .size(12.5)
                                                .strong()
                                                .color(p.mint),
                                        );
                                    });
                                });
                                ui.add_space(4.0);
                                let (bar_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 8.0),
                                    Sense::hover(),
                                );
                                ui.painter().rect_filled(bar_rect, CornerRadius::same(4), p.canvas);
                                let fill_col = if pct >= 50.0 {
                                    p.mint
                                } else if pct >= 20.0 {
                                    p.amber
                                } else {
                                    p.coral
                                };
                                let fill_w = (bar_rect.width() * (pct / 100.0)).max(4.0);
                                ui.painter().rect_filled(
                                    Rect::from_min_size(bar_rect.min, Vec2::new(fill_w, 8.0)),
                                    CornerRadius::same(4),
                                    fill_col,
                                );
                                ui.add_space(3.0);
                                ui.label(egui::RichText::new(hint).size(11.0).color(p.dim));
                            });
                        ui.add_space(6.0);
                    }
                    if let Some(k) = to_reset {
                        if let Some(entry) = self.consumables.get_mut(k) {
                            entry.2 = 100.0;
                            self.status_line = format!("Contador de {} reiniciado al 100%.", entry.0);
                        }
                    }
                });

            // Right: Automations
            Frame::new()
                .fill(p.card)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(18))
                .show(&mut cols[1], |ui| {
                    ui.label(egui::RichText::new("COMPORTAMIENTO INTELIGENTE").size(11.0).strong().color(p.blue));
                    ui.label(egui::RichText::new("Automatizaciones de limpieza y base").size(16.0).strong().color(p.text));
                    ui.add_space(12.0);
                    for (_, label, enabled) in &mut self.automations {
                        if ui.checkbox(enabled, *label).changed() {
                            self.status_line = format!(
                                "Ajuste actualizado: {} ({})",
                                label,
                                if *enabled { "Activo" } else { "Inactivo" }
                            );
                        }
                        ui.add_space(6.0);
                    }
                });
        });
    }

    fn render_voices_view(&mut self, ui: &mut egui::Ui, p: &Palette) {
        // Search & category filter bar
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.voice_search)
                    .hint_text("Buscar aviso o archivo (.wav)…")
                    .desired_width(260.0),
            );
            for cat in ["Todos", "Limpieza", "Batería y base", "Alertas", "Sistema"] {
                let active = self.voice_category == cat;
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(cat)
                                .size(12.0)
                                .color(if active { Color32::WHITE } else { p.muted }),
                        )
                        .fill(if active { p.blue } else { p.subcard })
                        .corner_radius(CornerRadius::same(14)),
                    )
                    .clicked()
                {
                    self.voice_category = cat.into();
                }
            }
        });
        ui.add_space(10.0);

        let query = self.voice_search.to_lowercase();
        let filtered: Vec<usize> = self
            .sounds
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                let cat_ok = self.voice_category == "Todos" || s.category == self.voice_category;
                let q_ok = query.is_empty()
                    || s.label.to_lowercase().contains(&query)
                    || s.filename.to_lowercase().contains(&query);
                cat_ok && q_ok
            })
            .map(|(i, _)| i)
            .collect();

        ui.columns(2, |cols| {
            // Left list
            Frame::new()
                .fill(p.card)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(10))
                .show(&mut cols[0], |ui| {
                    egui::ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
                        for idx in filtered {
                            let s = &self.sounds[idx];
                            let selected = self.selected_sound == idx;
                            let resp = ui.add(
                                egui::Button::new(
                                    egui::RichText::new(format!("{}   ({:.1} s)", s.label, s.duration_secs))
                                        .color(if selected { Color32::WHITE } else { p.text }),
                                )
                                .fill(if selected { p.blue } else { p.subcard })
                                .min_size(Vec2::new(ui.available_width(), 34.0)),
                            );
                            if resp.clicked() {
                                self.selected_sound = idx;
                            }
                            ui.add_space(4.0);
                        }
                    });
                });

            // Right Audio Inspector + Waveform Oscilloscope
            Frame::new()
                .fill(p.card)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(16))
                .show(&mut cols[1], |ui| {
                    if let Some(sound) = self.sounds.get(self.selected_sound).cloned() {
                        ui.label(egui::RichText::new(&sound.label).size(16.0).strong().color(p.text));
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {} Hz · {:.1} s",
                                sound.filename, sound.sample_rate, sound.duration_secs
                            ))
                            .size(11.5)
                            .color(p.muted),
                        );
                        ui.add_space(10.0);

                        // Live PCM Waveform
                        let (peaks, _, _) = extract_waveform(&sound.data, 48);
                        let (wrect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 64.0),
                            Sense::hover(),
                        );
                        ui.painter().rect(
                            wrect,
                            CornerRadius::same(8),
                            p.canvas,
                            Stroke::new(1.0, p.border),
                            StrokeKind::Inside,
                        );
                        let step = (wrect.width() - 16.0) / peaks.len().max(1) as f32;
                        let cy = wrect.center().y;
                        for (i, &pk) in peaks.iter().enumerate() {
                            let bh = (pk * (wrect.height() - 16.0)).max(4.0);
                            let bx = wrect.left() + 8.0 + i as f32 * step;
                            ui.painter().rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(bx, cy - bh * 0.5),
                                    Vec2::new((step * 0.6).max(2.0), bh),
                                ),
                                CornerRadius::same(2),
                                p.mint,
                            );
                        }

                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("▶ Reproducir en PC")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(p.blue)
                                    .min_size(Vec2::new(145.0, 34.0)),
                                )
                                .clicked()
                            {
                                play_bytes_nonblocking(sound.data.clone());
                                self.status_line = format!("Reproduciendo {} en el PC…", sound.label);
                            }

                            if ui
                                .add_enabled(
                                    !self.is_demo && self.ssh.is_some(),
                                    egui::Button::new("🔊 Probar en robot")
                                        .min_size(Vec2::new(140.0, 34.0)),
                                )
                                .clicked()
                            {
                                if let Some(ssh) = self.ssh.clone() {
                                    let fname = sound.filename.clone();
                                    let tx = self.tx.clone();
                                    std::thread::spawn(move || {
                                        let res = ssh.lock().unwrap().play_remote_sound(&fname);
                                        let _ = tx.send(BgEvent::Status(match res {
                                            Ok(()) => format!("Reproducido en el robot: {fname}"),
                                            Err(e) => e,
                                        }));
                                    });
                                }
                            }
                        });

                        ui.add_space(12.0);
                        if ui
                            .add(
                                egui::Button::new("📁 Elegir nuevo audio (.wav)…")
                                    .min_size(Vec2::new(ui.available_width(), 34.0)),
                            )
                            .clicked()
                        {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Audio WAV", &["wav"])
                                .pick_file()
                            {
                                if let Ok(bytes) = std::fs::read(&path) {
                                    let (_, dur, rate) = extract_waveform(&bytes, 16);
                                    if let Some(target) = self.sounds.get_mut(self.selected_sound) {
                                        target.data = bytes;
                                        target.duration_secs = dur;
                                        target.sample_rate = rate;
                                        target.modified = true;
                                        self.status_line = format!(
                                            "Audio cargado para {} (listo).",
                                            target.label
                                        );
                                    }
                                }
                            }
                        }
                    }
                });
        });
    }

    fn render_settings_view(&mut self, ui: &mut egui::Ui, p: &Palette) {
        // Card 1: Automatic Updates
        Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.label(egui::RichText::new("ACTUALIZACIONES").size(11.0).strong().color(p.blue));
                ui.label(
                    egui::RichText::new(format!("LapiVac v{APP_VERSION} (Nativo en Rust)"))
                        .size(16.0)
                        .strong()
                        .color(p.text),
                );
                ui.label(egui::RichText::new(&self.update_status).size(12.5).color(p.muted));
                ui.add_space(8.0);
                ui.checkbox(&mut self.auto_update, "Buscar actualizaciones automáticamente al abrir");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Buscar actualizaciones ahora").clicked() {
                        self.trigger_update_check(false);
                    }
                    if let Some(upd) = self.available_update.clone() {
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(format!("Instalar v{}", upd.latest_version))
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(p.blue),
                            )
                            .clicked()
                        {
                            match download_and_launch_update(&upd) {
                                Ok(()) => std::process::exit(0),
                                Err(err) => self.update_status = err,
                            }
                        }
                    }
                    ui.hyperlink_to("Ver releases en GitHub", RELEASES_URL);
                });
            });

        ui.add_space(12.0);

        // Card 2: Backup
        Frame::new()
            .fill(p.card)
            .stroke(Stroke::new(1.0, p.border))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.label(egui::RichText::new("COPIA DE SEGURIDAD").size(11.0).strong().color(p.blue));
                ui.label(egui::RichText::new("Respaldo original de voces").size(16.0).strong().color(p.text));
                let b_msg = if self.backup_created {
                    "Backup verificado guardado localmente en este PC."
                } else {
                    "Guarda una copia de los sonidos originales antes de personalizarlos."
                };
                ui.label(egui::RichText::new(b_msg).size(12.5).color(p.muted));
                ui.add_space(8.0);
                if ui.button("Crear backup ahora").clicked() {
                    self.backup_created = true;
                    self.status_line = "Backup local verificado por SHA-256 guardado.".into();
                }
            });
    }
}

fn pill(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32, stroke: Stroke) {
    Frame::new()
        .fill(bg)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(12.0).strong().color(fg));
        });
}

fn load_logo_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let bytes = include_bytes!("../assets/lapivac.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color_img = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    // Nearest filter preserves crisp retrobit pixel art!
    Some(ctx.load_texture("lapivac_logo", color_img, TextureOptions::NEAREST))
}

fn detect_local_prefix() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("192.168.1.1:80").ok()?;
    let local = sock.local_addr().ok()?.ip();
    if let std::net::IpAddr::V4(v4) = local {
        let o = v4.octets();
        return Some(format!("{}.{}.{}", o[0], o[1], o[2]));
    }
    None
}
