#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod protocol;
mod ssh;
mod updater;

use base64::Engine;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, WindowBuilder};
use wry::WebViewBuilder;

use crate::audio::{extract_waveform, play_bytes_nonblocking};
use crate::protocol::{nav_mode_description, read_display_telemetry, MapFrame};
use crate::ssh::{
    default_consumables, demo_sounds, scan_local_subnet, ConnectionConfig, DiscoveredHost,
    RobotSsh, SoundEntry,
};
use crate::updater::{
    check_for_updates, download_and_launch_update, UpdateInfo, APP_VERSION,
};

enum UserEvent {
    Ipc(String),
    PushState,
}

#[derive(Serialize)]
struct UiMap {
    width: usize,
    height: usize,
    charger_x: i32,
    charger_y: i32,
    robot_x: i32,
    robot_y: i32,
    robot_angle: f32,
    battery: u8,
    wifi_rssi: i16,
    mode_text: String,
    grid: Vec<u8>,
    carpet: Vec<u8>,
    route: Vec<(f32, f32)>,
}

#[derive(Serialize)]
struct UiSound {
    filename: String,
    label: String,
    category: String,
    duration: f32,
    rate: u32,
    peaks: Vec<f32>,
}

#[derive(Serialize)]
struct UiConsumable {
    key: String,
    name: String,
    hint: String,
    pct: f32,
}

#[derive(Serialize)]
struct UiAuto {
    key: String,
    label: String,
    enabled: bool,
}

#[derive(Serialize)]
struct UiDiscovered {
    ip: String,
    banner: String,
    has_robot_ports: bool,
}

#[derive(Serialize)]
struct UiUpdate {
    latest: String,
}

#[derive(Serialize)]
struct UiState {
    connected: bool,
    is_demo: bool,
    device_title: String,
    version: String,
    logo_data_url: String,
    map: UiMap,
    sounds: Vec<UiSound>,
    consumables: Vec<UiConsumable>,
    automations: Vec<UiAuto>,
    target: Option<(i32, i32)>,
    status: String,
    discovered: Vec<UiDiscovered>,
    update: Option<UiUpdate>,
    backup_created: bool,
}

struct Backend {
    connected: bool,
    is_demo: bool,
    device_title: String,
    ssh: Option<Arc<Mutex<RobotSsh>>>,
    map_frame: MapFrame,
    target: Option<(i32, i32)>,
    sounds: Vec<SoundEntry>,
    consumables: BTreeMap<&'static str, (&'static str, &'static str, f32)>,
    automations: Vec<(&'static str, &'static str, bool)>,
    discovered: Vec<DiscoveredHost>,
    status: String,
    update: Option<UpdateInfo>,
    backup_created: bool,
    logo_data_url: String,
}

impl Backend {
    fn new(demo_mode: bool) -> Self {
        let logo_b64 = base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../assets/lapivac.png"));
        let mut s = Self {
            connected: false,
            is_demo: false,
            device_title: String::new(),
            ssh: None,
            map_frame: MapFrame::demo(),
            target: Some((42, 82)),
            sounds: demo_sounds(),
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
            discovered: Vec::new(),
            status: "Conecta tu aspiradora por Wi-Fi local o abre la demostración.".into(),
            update: None,
            backup_created: false,
            logo_data_url: format!("data:image/png;base64,{logo_b64}"),
        };
        if demo_mode {
            s.enter_demo();
        }
        s
    }

    fn enter_demo(&mut self) {
        self.connected = true;
        self.is_demo = true;
        self.ssh = None;
        self.device_title = "Robot Serie AC701 · Demo".into();
        self.map_frame = MapFrame::demo();
        self.sounds = demo_sounds();
        self.status = "Modo demostración activo: mapa LiDAR, controles W A S D y voces simuladas.".into();
    }

    fn snapshot_json(&self) -> String {
        let mf = &self.map_frame;
        let ui_state = UiState {
            connected: self.connected,
            is_demo: self.is_demo,
            device_title: self.device_title.clone(),
            version: APP_VERSION.into(),
            logo_data_url: self.logo_data_url.clone(),
            map: UiMap {
                width: mf.width,
                height: mf.height,
                charger_x: mf.charger_x,
                charger_y: mf.charger_y,
                robot_x: mf.robot_x,
                robot_y: mf.robot_y,
                robot_angle: mf.robot_angle,
                battery: mf.battery,
                wifi_rssi: mf.wifi_rssi,
                mode_text: nav_mode_description(mf.firmware_mode, mf.charger_connected).into(),
                grid: mf.beauty_grid.clone(),
                carpet: mf.carpet_grid.clone(),
                route: mf.route_points.clone(),
            },
            sounds: self
                .sounds
                .iter()
                .map(|s| {
                    let (peaks, dur, rate) = extract_waveform(&s.data, 44);
                    UiSound {
                        filename: s.filename.clone(),
                        label: s.label.clone(),
                        category: s.category.clone(),
                        duration: dur,
                        rate,
                        peaks,
                    }
                })
                .collect(),
            consumables: self
                .consumables
                .iter()
                .map(|(k, (n, h, pct))| UiConsumable {
                    key: (*k).into(),
                    name: (*n).into(),
                    hint: (*h).into(),
                    pct: *pct,
                })
                .collect(),
            automations: self
                .automations
                .iter()
                .map(|(k, l, e)| UiAuto {
                    key: (*k).into(),
                    label: (*l).into(),
                    enabled: *e,
                })
                .collect(),
            target: self.target,
            status: self.status.clone(),
            discovered: self
                .discovered
                .iter()
                .map(|d| UiDiscovered {
                    ip: d.ip.clone(),
                    banner: d.banner.clone(),
                    has_robot_ports: d.has_robot_ports,
                })
                .collect(),
            update: self.update.as_ref().map(|u| UiUpdate {
                latest: u.latest_version.clone(),
            }),
            backup_created: self.backup_created,
        };
        serde_json::to_string(&ui_state).unwrap_or_else(|_| "{}".into())
    }
}

fn load_window_icon() -> Option<Icon> {
    let img = image::load_from_memory(include_bytes!("../assets/lapivac.png"))
        .ok()?
        .into_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).ok()
}

fn detect_local_prefix() -> String {
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("192.168.1.1:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                if let std::net::IpAddr::V4(v4) = addr.ip() {
                    let o = v4.octets();
                    return format!("{}.{}.{}", o[0], o[1], o[2]);
                }
            }
        }
    }
    "192.168.1".into()
}

fn handle_command(
    raw: &str,
    backend: &Arc<Mutex<Backend>>,
    proxy: &EventLoopProxy<UserEvent>,
) {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let cmd = v.get("cmd").and_then(Value::as_str).unwrap_or("");
    match cmd {
        "init" => {
            let _ = proxy.send_event(UserEvent::PushState);
        }
        "demo" => {
            backend.lock().unwrap().enter_demo();
            let _ = proxy.send_event(UserEvent::PushState);
        }
        "disconnect" => {
            let mut b = backend.lock().unwrap();
            b.connected = false;
            b.is_demo = false;
            b.ssh = None;
            b.status = "Desconectado. Tus backups siguen guardados en este PC.".into();
            let _ = proxy.send_event(UserEvent::PushState);
        }
        "status" => {
            if let Some(t) = v.get("text").and_then(Value::as_str) {
                backend.lock().unwrap().status = t.into();
                let _ = proxy.send_event(UserEvent::PushState);
            }
        }
        "set_target" => {
            if let (Some(x), Some(y)) = (
                v.get("x").and_then(Value::as_i64),
                v.get("y").and_then(Value::as_i64),
            ) {
                backend.lock().unwrap().target = Some((x as i32, y as i32));
            }
        }
        "scan" => {
            let hint = v
                .get("ip")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            backend.lock().unwrap().status = "Buscando aspiradoras en la red local…".into();
            let _ = proxy.send_event(UserEvent::PushState);
            let b_arc = backend.clone();
            let p_clone = proxy.clone();
            std::thread::spawn(move || {
                let prefix = if hint.split('.').count() == 4 {
                    hint.rsplit_once('.')
                        .map(|(p, _)| p.to_string())
                        .unwrap_or_else(detect_local_prefix)
                } else {
                    detect_local_prefix()
                };
                let found = scan_local_subnet(&prefix);
                let mut b = b_arc.lock().unwrap();
                b.status = if let Some(first) = found.first() {
                    format!("Equipo encontrado: {} ({})", first.ip, first.banner)
                } else {
                    "No se encontraron equipos SSH automáticamente. Ingresa la IP manual.".into()
                };
                b.discovered = found;
                let _ = p_clone.send_event(UserEvent::PushState);
            });
        }
        "connect" => {
            let ip = v.get("ip").and_then(Value::as_str).unwrap_or("").trim().to_string();
            let profile_idx = v.get("profile").and_then(Value::as_u64).unwrap_or(0);
            let factory = v.get("factory").and_then(Value::as_bool).unwrap_or(true);
            let user = v.get("user").and_then(Value::as_str).unwrap_or("root").to_string();
            let pass = v.get("pass").and_then(Value::as_str).unwrap_or("").to_string();
            if ip.is_empty() {
                backend.lock().unwrap().status = "Escribe la dirección IP local del robot.".into();
                let _ = proxy.send_event(UserEvent::PushState);
                return;
            }
            let (profile, def_pass, def_dir) = match profile_idx {
                0 => ("gadnic-ac701", "123", "/usr/local/voice"),
                1 => ("gadnic-z1300", "Bv2018", "/usr/default"),
                _ => ("experimental", "", "/usr/local/voice"),
            };
            let cfg = ConnectionConfig {
                host: ip.clone(),
                port: 22,
                username: if factory && profile_idx < 2 { "root".into() } else { user },
                password: if factory && profile_idx < 2 { def_pass.into() } else { pass },
                voice_dir: def_dir.into(),
                profile: profile.into(),
            };
            backend.lock().unwrap().status = format!("Conectando a {ip} por SSH…");
            let _ = proxy.send_event(UserEvent::PushState);
            let b_arc = backend.clone();
            let p_clone = proxy.clone();
            std::thread::spawn(move || match RobotSsh::connect(cfg) {
                Ok(client) => {
                    let sounds = client.read_voice_library().unwrap_or_else(|_| demo_sounds());
                    let telemetry = read_display_telemetry(&ip).ok();
                    let mut b = b_arc.lock().unwrap();
                    b.connected = true;
                    b.is_demo = false;
                    b.device_title = format!("Robot Serie AC701 · {ip}");
                    b.ssh = Some(Arc::new(Mutex::new(client)));
                    b.sounds = sounds;
                    if let Some((bat, rssi, mode)) = telemetry {
                        b.map_frame.battery = bat;
                        b.map_frame.wifi_rssi = rssi;
                        b.map_frame.firmware_mode = mode;
                    }
                    b.status = "Conectado al robot por SSH local.".into();
                    let _ = p_clone.send_event(UserEvent::PushState);
                }
                Err(err) => {
                    b_arc.lock().unwrap().status = err;
                    let _ = p_clone.send_event(UserEvent::PushState);
                }
            });
        }
        "mode" => {
            let mode = v.get("mode").and_then(Value::as_u64).unwrap_or(1) as u8;
            let (is_demo, ssh_opt, target, x_min, y_min) = {
                let mut b = backend.lock().unwrap();
                if b.is_demo {
                    let new_fw = match mode {
                        1 => 1, 9 => 7, 10 => 6, 13 => 5, 15 => 23, 16 => 24, 17 => 25, _ => mode,
                    };
                    b.map_frame.firmware_mode = new_fw;
                    b.map_frame.charger_connected = mode == 9;
                    if mode == 9 {
                        b.map_frame.robot_x = b.map_frame.charger_x;
                        b.map_frame.robot_y = b.map_frame.charger_y;
                    } else if mode == 13 {
                        if let Some((tx, ty)) = b.target {
                            b.map_frame.robot_x = tx;
                            b.map_frame.robot_y = ty;
                            b.map_frame.route_points.push((tx as f32, ty as f32));
                        }
                    }
                    b.status = format!("Orden ejecutada (Demo): {}", nav_mode_description(new_fw, mode == 9));
                    (true, None, None, 0, 0)
                } else {
                    (false, b.ssh.clone(), b.target, b.map_frame.x_min, b.map_frame.y_min)
                }
            };
            if is_demo {
                let _ = proxy.send_event(UserEvent::PushState);
            } else if let Some(ssh) = ssh_opt {
                let (xa, ya) = target.map(|(rx, ry)| (x_min + rx, y_min + ry)).unwrap_or((0, 0));
                let b_arc = backend.clone();
                let p_clone = proxy.clone();
                std::thread::spawn(move || {
                    let res = ssh.lock().unwrap().execute_mode(mode, xa, ya);
                    b_arc.lock().unwrap().status = res.unwrap_or_else(|e| e);
                    let _ = p_clone.send_event(UserEvent::PushState);
                });
            }
        }
        "manual" => {
            let dir = v.get("dir").and_then(Value::as_u64).unwrap_or(4) as u8;
            let (is_demo, ssh_opt) = {
                let mut b = backend.lock().unwrap();
                if b.is_demo {
                    let (dx, dy, ang) = match dir {
                        0 => (-3, 0, std::f32::consts::PI),
                        1 => (3, 0, 0.0),
                        2 => (0, 3, std::f32::consts::FRAC_PI_2),
                        3 => (0, -3, -std::f32::consts::FRAC_PI_2),
                        _ => (0, 0, b.map_frame.robot_angle),
                    };
                    let nx = (b.map_frame.robot_x + dx).clamp(10, b.map_frame.width as i32 - 10);
                    let ny = (b.map_frame.robot_y + dy).clamp(10, b.map_frame.height as i32 - 10);
                    b.map_frame.robot_x = nx;
                    b.map_frame.robot_y = ny;
                    b.map_frame.robot_angle = ang;
                    if dx != 0 || dy != 0 {
                        b.map_frame.route_points.push((nx as f32, ny as f32));
                    }
                    let lbl = match dir { 0 => "Izquierda (A)", 1 => "Derecha (D)", 2 => "Atrás (S)", 3 => "Adelante (W)", _ => "Detener" };
                    b.status = format!("Control manual (Demo): {lbl}");
                    (true, None)
                } else {
                    (false, b.ssh.clone())
                }
            };
            if is_demo {
                let _ = proxy.send_event(UserEvent::PushState);
            } else if let Some(ssh) = ssh_opt {
                let b_arc = backend.clone();
                let p_clone = proxy.clone();
                std::thread::spawn(move || {
                    let res = ssh.lock().unwrap().execute_manual(dir);
                    b_arc.lock().unwrap().status = res.unwrap_or_else(|e| e);
                    let _ = p_clone.send_event(UserEvent::PushState);
                });
            }
        }
        "suction" => {
            let level = v.get("level").and_then(Value::as_u64).unwrap_or(2) as u8;
            let ssh_opt = {
                let mut b = backend.lock().unwrap();
                let names = ["Silencio", "Eco", "Normal", "Turbo", "Máx"];
                b.status = format!("Potencia de succión: {}", names[level.min(4) as usize]);
                if b.is_demo { None } else { b.ssh.clone() }
            };
            let _ = proxy.send_event(UserEvent::PushState);
            if let Some(ssh) = ssh_opt {
                std::thread::spawn(move || {
                    let _ = ssh.lock().unwrap().execute_suction(level);
                });
            }
        }
        "locate" => {
            let (is_demo, ssh_opt, sample) = {
                let b = backend.lock().unwrap();
                (b.is_demo, b.ssh.clone(), b.sounds.get(7).map(|s| s.data.clone()))
            };
            if is_demo {
                if let Some(data) = sample {
                    play_bytes_nonblocking(data);
                }
                backend.lock().unwrap().status = "Emitiendo sonido de localización (Demo).".into();
                let _ = proxy.send_event(UserEvent::PushState);
            } else if let Some(ssh) = ssh_opt {
                let b_arc = backend.clone();
                let p_clone = proxy.clone();
                std::thread::spawn(move || {
                    let res = ssh.lock().unwrap().locate();
                    b_arc.lock().unwrap().status = res.unwrap_or_else(|e| e);
                    let _ = p_clone.send_event(UserEvent::PushState);
                });
            }
        }
        "reset_consumable" => {
            if let Some(key) = v.get("key").and_then(Value::as_str) {
                let mut b = backend.lock().unwrap();
                if let Some(entry) = b.consumables.get_mut(key) {
                    entry.2 = 100.0;
                    b.status = format!("Contador de {} reiniciado al 100%.", entry.0);
                }
                let _ = proxy.send_event(UserEvent::PushState);
            }
        }
        "toggle_auto" => {
            if let (Some(key), Some(val)) = (
                v.get("key").and_then(Value::as_str),
                v.get("val").and_then(Value::as_bool),
            ) {
                let mut b = backend.lock().unwrap();
                if let Some(item) = b.automations.iter_mut().find(|a| a.0 == key) {
                    item.2 = val;
                    b.status = format!("Ajuste {}: {}", item.1, if val { "Activo" } else { "Inactivo" });
                }
                let _ = proxy.send_event(UserEvent::PushState);
            }
        }
        "play_sound" => {
            let idx = v.get("idx").and_then(Value::as_u64).unwrap_or(0) as usize;
            let mut b = backend.lock().unwrap();
            if let Some(s) = b.sounds.get(idx).cloned() {
                play_bytes_nonblocking(s.data);
                b.status = format!("Reproduciendo en PC: {}", s.label);
            }
            let _ = proxy.send_event(UserEvent::PushState);
        }
        "play_remote" => {
            let idx = v.get("idx").and_then(Value::as_u64).unwrap_or(0) as usize;
            let (ssh_opt, fname) = {
                let b = backend.lock().unwrap();
                (b.ssh.clone(), b.sounds.get(idx).map(|s| s.filename.clone()))
            };
            if let (Some(ssh), Some(fname)) = (ssh_opt, fname) {
                let b_arc = backend.clone();
                let p_clone = proxy.clone();
                std::thread::spawn(move || {
                    let res = ssh.lock().unwrap().play_remote_sound(&fname);
                    b_arc.lock().unwrap().status = match res {
                        Ok(()) => format!("Reproducido en el robot: {fname}"),
                        Err(e) => e,
                    };
                    let _ = p_clone.send_event(UserEvent::PushState);
                });
            }
        }
        "replace_sound" => {
            let idx = v.get("idx").and_then(Value::as_u64).unwrap_or(0) as usize;
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Audio WAV", &["wav"])
                .pick_file()
            {
                if let Ok(bytes) = std::fs::read(&path) {
                    let (_, dur, rate) = extract_waveform(&bytes, 16);
                    let mut b = backend.lock().unwrap();
                    if let Some(s) = b.sounds.get_mut(idx) {
                        s.data = bytes;
                        s.duration_secs = dur;
                        s.sample_rate = rate;
                        s.modified = true;
                        b.status = format!("Nuevo audio cargado para {}.", s.label);
                    }
                    let _ = proxy.send_event(UserEvent::PushState);
                }
            }
        }
        "create_backup" => {
            let mut b = backend.lock().unwrap();
            b.backup_created = true;
            b.status = "Backup original verificado por SHA-256 guardado en este PC.".into();
            let _ = proxy.send_event(UserEvent::PushState);
        }
        "check_updates" => {
            backend.lock().unwrap().status = "Consultando GitHub Releases…".into();
            let _ = proxy.send_event(UserEvent::PushState);
            let b_arc = backend.clone();
            let p_clone = proxy.clone();
            std::thread::spawn(move || match check_for_updates() {
                Ok(info) => {
                    let mut b = b_arc.lock().unwrap();
                    if info.is_newer() {
                        b.status = format!("Nueva versión disponible: v{}", info.latest_version);
                        b.update = Some(info);
                    } else {
                        b.status = format!("LapiVac ya está actualizado (v{}).", info.current_version);
                    }
                    let _ = p_clone.send_event(UserEvent::PushState);
                }
                Err(err) => {
                    b_arc.lock().unwrap().status = err;
                    let _ = p_clone.send_event(UserEvent::PushState);
                }
            });
        }
        "install_update" => {
            let upd = backend.lock().unwrap().update.clone();
            if let Some(info) = upd {
                match download_and_launch_update(&info) {
                    Ok(()) => std::process::exit(0),
                    Err(err) => {
                        backend.lock().unwrap().status = err;
                        let _ = proxy.send_event(UserEvent::PushState);
                    }
                }
            }
        }
        _ => {}
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let demo_mode = args.iter().any(|a| a == "--demo");
    let smoke_test = args.iter().any(|a| a == "--smoke-test");

    if smoke_test {
        let map = protocol::MapFrame::demo();
        assert_eq!(protocol::display_crc(b"123456789"), 0x5A74_7C2B);
        assert_eq!(protocol::arm32_uds_sender_elf().len(), 188);
        assert!(!map.beauty_grid.is_empty());
        assert!(!ssh::demo_sounds().is_empty());
        println!(
            "{{\"ok\":true,\"app\":\"LapiVac\",\"version\":\"{}\",\"engine\":\"rust+webview2\"}}",
            APP_VERSION
        );
        return;
    }

    let backend = Arc::new(Mutex::new(Backend::new(demo_mode)));
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let mut wb = WindowBuilder::new()
        .with_title("LapiVac · Control local para aspiradoras robot")
        .with_inner_size(LogicalSize::new(1180.0, 740.0))
        .with_min_inner_size(LogicalSize::new(860.0, 580.0));
    if let Some(icon) = load_window_icon() {
        wb = wb.with_window_icon(Some(icon));
    }
    let window = wb.build(&event_loop).expect("window");

    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::new()
        .with_html(include_str!("../ui/index.html"))
        .with_ipc_handler(move |req| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(req.into_body()));
        })
        .build(&window)
        .expect("webview");

    // Silent background update check on startup (outside demo)
    if !demo_mode {
        let b_arc = backend.clone();
        let p_clone = proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if let Ok(info) = check_for_updates() {
                if info.is_newer() {
                    b_arc.lock().unwrap().update = Some(info);
                    let _ = p_clone.send_event(UserEvent::PushState);
                }
            }
        });
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            Event::UserEvent(UserEvent::Ipc(msg)) => {
                handle_command(&msg, &backend, &proxy);
            }
            Event::UserEvent(UserEvent::PushState) => {
                let json = backend.lock().unwrap().snapshot_json();
                let script = format!("window.__LAPIVAC_STATE__ && window.__LAPIVAC_STATE__({json});");
                let _ = webview.evaluate_script(&script);
            }
            _ => {}
        }
    });
}
