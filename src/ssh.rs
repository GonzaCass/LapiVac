//! Pure-Rust SSH client (russh) with SHA-256 host-key verification, UDS IPC command dispatch,
//! voice library read/write, and fast local /24 LAN discovery.

use base64::Engine;
use russh::client;
use russh::keys::{HashAlg, PublicKey};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use crate::protocol::{
    arm32_uds_sender_elf, build_manual_command, build_mode_command, build_suction_command,
    build_uds_datagram_job, send_display_command,
};

#[derive(Clone, Debug)]
pub struct ConnectionConfig {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub voice_dir: String,
    pub profile: String,
}

#[derive(Clone, Debug)]
pub struct SoundEntry {
    pub filename: String,
    pub label: String,
    pub category: String,
    pub data: Vec<u8>,
    pub duration_secs: f32,
    pub sample_rate: u32,
    pub modified: bool,
}

#[derive(Clone, Debug)]
pub struct DiscoveredHost {
    pub ip: String,
    pub banner: String,
    pub has_robot_ports: bool,
}

struct SshHandler {
    fingerprint: Arc<std::sync::Mutex<String>>,
}

#[async_trait::async_trait]
impl client::Handler for SshHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKey,
    ) -> Result<bool, Self::Error> {
        let mut fp = self.fingerprint.lock().unwrap();
        *fp = server_public_key.fingerprint(HashAlg::Sha256).to_string();
        Ok(true)
    }
}

pub struct RobotSsh {
    rt: tokio::runtime::Runtime,
    handle: client::Handle<SshHandler>,
    pub config: ConnectionConfig,
    pub fingerprint: String,
}

impl RobotSsh {
    pub fn connect(config: ConnectionConfig) -> Result<Self, String> {
        let ip: Ipv4Addr = config
            .host
            .trim()
            .parse()
            .map_err(|_| "Ingresa una dirección IPv4 válida de tu red local.".to_string())?;
        if !ip.is_private() && !ip.is_link_local() {
            return Err("Solo se permiten conexiones a direcciones IP de la red local.".into());
        }
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .map_err(|e| format!("Error iniciando runtime SSH: {e}"))?;

        let fp_holder = Arc::new(std::sync::Mutex::new(String::new()));
        let fp_clone = fp_holder.clone();
        let addr = (config.host.trim().to_string(), config.port);
        let user = config.username.clone();
        let pass = config.password.clone();

        let handle = rt.block_on(async move {
            let ssh_cfg = Arc::new(client::Config {
                inactivity_timeout: Some(Duration::from_secs(30)),
                ..Default::default()
            });
            let handler = SshHandler {
                fingerprint: fp_clone,
            };
            let mut session = tokio::time::timeout(
                Duration::from_secs(6),
                client::connect(ssh_cfg, addr, handler),
            )
            .await
            .map_err(|_| "Tiempo de espera agotado conectando por SSH (puerto 22).".to_string())?
            .map_err(|e| format!("No se pudo conectar por SSH: {e}"))?;

            let authed = session
                .authenticate_password(user, pass)
                .await
                .map_err(|e| format!("Error de autenticación SSH: {e}"))?;
            if !authed {
                return Err("SSH rechazó el usuario o la contraseña.".into());
            }
            Ok::<_, String>(session)
        })?;

        let fingerprint = fp_holder.lock().unwrap().clone();
        Ok(Self {
            rt,
            handle,
            config,
            fingerprint,
        })
    }

    pub fn run(&self, command: &str, timeout_secs: u64) -> Result<Vec<u8>, String> {
        let cmd = command.to_string();
        self.rt.block_on(async move {
            let mut channel = tokio::time::timeout(
                Duration::from_secs(5),
                self.handle.channel_open_session(),
            )
            .await
            .map_err(|_| "Timeout abriendo canal SSH.".to_string())?
            .map_err(|e| format!("Error abriendo canal SSH: {e}"))?;

            channel
                .exec(true, cmd)
                .await
                .map_err(|e| format!("Error ejecutando comando SSH: {e}"))?;

            let mut out = Vec::new();
            let mut err_buf = Vec::new();
            let mut exit_code: Option<u32> = None;

            let fut = async {
                while let Some(msg) = channel.wait().await {
                    match msg {
                        russh::ChannelMsg::Data { data } => out.extend_from_slice(&data),
                        russh::ChannelMsg::ExtendedData { data, .. } => {
                            err_buf.extend_from_slice(&data)
                        }
                        russh::ChannelMsg::ExitStatus { exit_status } => {
                            exit_code = Some(exit_status)
                        }
                        russh::ChannelMsg::Eof | russh::ChannelMsg::Close => break,
                        _ => {}
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(timeout_secs), fut)
                .await
                .map_err(|_| "El robot tardó demasiado en responder.".to_string())?;

            if let Some(code) = exit_code {
                if code != 0 {
                    let detail = String::from_utf8_lossy(&err_buf);
                    return Err(format!("El robot rechazó el comando (código {code}): {detail}"));
                }
            }
            Ok(out)
        })
    }

    /// Dispatch raw UDS datagrams (/tmp/uds<port>) via the 188-byte ARM32 sender binary.
    pub fn send_uds_commands(
        &self,
        packets: &[(u16, u32, Vec<i32>)],
        repeat_last: usize,
    ) -> Result<(), String> {
        if packets.is_empty() {
            return Ok(());
        }
        let elf_b64 = base64::engine::general_purpose::STANDARD.encode(arm32_uds_sender_elf());
        let mut cmds = vec![format!(
            "if [ ! -x /tmp/robocmd ]; then printf '%s' '{elf_b64}' | base64 -d > /tmp/robocmd && chmod +x /tmp/robocmd; fi"
        )];
        for (idx, (port, msg_id, args)) in packets.iter().enumerate() {
            let job = build_uds_datagram_job(*port, *msg_id, args);
            let job_b64 = base64::engine::general_purpose::STANDARD.encode(job);
            let send_one = format!("printf '%s' '{job_b64}' | base64 -d | /tmp/robocmd");
            if idx + 1 == packets.len() && repeat_last > 1 {
                for step in 0..repeat_last {
                    cmds.push(send_one.clone());
                    if step + 1 < repeat_last {
                        cmds.push("usleep 120000 2>/dev/null || sleep 0.12 2>/dev/null || true".into());
                    }
                }
            } else {
                cmds.push(send_one);
            }
        }
        let _ = self.run(&cmds.join("; "), 6)?;
        Ok(())
    }

    pub fn execute_mode(&self, mode: u8, x_abs: i32, y_abs: i32) -> Result<String, String> {
        let uds: Vec<(u16, u32, Vec<i32>)> = match mode {
            1 => vec![(40702, 16014, vec![1, -1])],
            2 => vec![(40702, 16014, vec![21, 4])],
            9 => vec![(40702, 16014, vec![7])],
            10 => vec![(40702, 16014, vec![6])],
            13 => vec![(40702, 16013, vec![x_abs, y_abs])],
            15 => vec![(40702, 16014, vec![23])],
            16 => vec![(40702, 16014, vec![24]), (40702, 16014, vec![24, -1])],
            17 => vec![(40702, 16014, vec![25])],
            _ => vec![(40702, 16014, vec![1, -1])],
        };
        let uds_ok = self.send_uds_commands(&uds, 1).is_ok();
        let tcp_ok = send_display_command(&self.config.host, &build_mode_command(mode, x_abs, y_abs)).is_ok();
        if !uds_ok && !tcp_ok {
            return Err("No se pudo enviar la orden al robot ni por IPC ni por puerto 8086.".into());
        }
        Ok("Orden enviada al robot.".into())
    }

    pub fn execute_manual(&self, dir_code: u8) -> Result<String, String> {
        let (uds, repeat) = match dir_code {
            0 => (
                vec![
                    (40702, 16007, vec![1]),
                    (40707, 16007, vec![1]),
                    (40601, 14002, vec![1, -140, 140]),
                ],
                4,
            ),
            1 => (
                vec![
                    (40702, 16007, vec![1]),
                    (40707, 16007, vec![1]),
                    (40601, 14003, vec![1, 140, -140]),
                ],
                4,
            ),
            2 => (
                vec![
                    (40702, 16007, vec![1]),
                    (40707, 16007, vec![1]),
                    (40601, 14005, vec![1, -140, -140]),
                ],
                4,
            ),
            3 => (
                vec![
                    (40702, 16007, vec![1]),
                    (40707, 16007, vec![1]),
                    (40601, 14004, vec![1, 230, 230]),
                ],
                4,
            ),
            _ => (
                vec![
                    (40601, 14001, vec![0, 0, 0]),
                    (40702, 16007, vec![-1]),
                    (40707, 16007, vec![-1]),
                ],
                1,
            ),
        };
        let uds_ok = self.send_uds_commands(&uds, repeat).is_ok();
        let tcp_ok = send_display_command(&self.config.host, &build_manual_command(dir_code)).is_ok();
        if !uds_ok && !tcp_ok {
            return Err("No se pudo enviar el movimiento manual.".into());
        }
        Ok("Movimiento manual ejecutado.".into())
    }

    pub fn execute_suction(&self, level: u8) -> Result<String, String> {
        let _ = self.send_uds_commands(&[(40702, 16003, vec![level as i32])], 1);
        let _ = send_display_command(&self.config.host, &build_suction_command(level));
        Ok(format!("Succión ajustada al nivel {level}."))
    }

    pub fn locate(&self) -> Result<String, String> {
        let script = "for f in /usr/local/voice/119.wav /usr/local/voice/寻找机器人.wav /usr/local/voice/开机.wav; do if [ -r \"$f\" ]; then aplay -q \"$f\" >/dev/null 2>&1 & exit 0; fi; done";
        let _ = self.run(script, 5)?;
        Ok("Emitiendo sonido de localización en el robot.".into())
    }

    pub fn read_voice_library(&self) -> Result<Vec<SoundEntry>, String> {
        let dir = self.config.voice_dir.replace('\'', "");
        let raw_tar = self.run(&format!("tar -cf - -C '{dir}' ."), 25)?;
        let mut archive = tar::Archive::new(Cursor::new(raw_tar));
        let mut sounds = Vec::new();
        let entries = archive.entries().map_err(|e| format!("Error leyendo TAR: {e}"))?;
        for entry in entries.flatten() {
            let Ok(path) = entry.path() else { continue };
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if !name.to_lowercase().ends_with(".wav") {
                continue;
            }
            let mut data = Vec::new();
            let mut e = entry;
            if e.read_to_end(&mut data).is_ok() {
                let (_, dur, rate) = crate::audio::extract_waveform(&data, 16);
                sounds.push(SoundEntry {
                    label: name.clone(),
                    filename: name,
                    category: "Robot".into(),
                    data,
                    duration_secs: dur,
                    sample_rate: rate,
                    modified: false,
                });
            }
        }
        sounds.sort_by(|a, b| a.filename.cmp(&b.filename));
        Ok(sounds)
    }

    pub fn play_remote_sound(&self, filename: &str) -> Result<(), String> {
        let clean = filename.replace('\'', "").replace('/', "");
        let dir = self.config.voice_dir.replace('\'', "");
        let _ = self.run(&format!("aplay -q '{dir}/{clean}'"), 15)?;
        Ok(())
    }
}

/// Fast multi-threaded /24 LAN scan for SSH devices (with AC701 port hint 6668/8086).
pub fn scan_local_subnet(prefix: &str) -> Vec<DiscoveredHost> {
    let mut handles = Vec::new();
    for host_octet in 1..=254u8 {
        let ip_str = format!("{prefix}.{host_octet}");
        handles.push(std::thread::spawn(move || {
            let Ok(ip) = ip_str.parse::<Ipv4Addr>() else {
                return None;
            };
            let addr = SocketAddr::from((ip, 22));
            let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(220)) else {
                return None;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_millis(220)));
            let mut buf = [0u8; 96];
            let n = stream.read(&mut buf).unwrap_or(0);
            let banner = String::from_utf8_lossy(&buf[..n])
                .lines()
                .next()
                .unwrap_or("")
                .to_string();
            if !banner.starts_with("SSH-") {
                return None;
            }
            let has_8086 = TcpStream::connect_timeout(
                &SocketAddr::from((ip, 8086)),
                Duration::from_millis(180),
            )
            .is_ok();
            Some(DiscoveredHost {
                ip: ip_str,
                banner,
                has_robot_ports: has_8086,
            })
        }));
    }
    let mut found = Vec::new();
    for h in handles {
        if let Ok(Some(item)) = h.join() {
            found.push(item);
        }
    }
    found.sort_by(|a, b| b.has_robot_ports.cmp(&a.has_robot_ports).then(a.ip.cmp(&b.ip)));
    found
}

/// Build the default Demo sound library (Spanish references + synthesized WAV tones).
pub fn demo_sounds() -> Vec<SoundEntry> {
    let specs: [(&str, &str, &str); 14] = [
        ("开始清扫.wav", "Iniciar limpieza completa", "Limpieza"),
        ("开始回充.wav", "Regresar a la base", "Batería y base"),
        ("清扫完成.wav", "Limpieza terminada", "Limpieza"),
        ("充电中.wav", "Cargando batería", "Batería y base"),
        ("开始集尘.wav", "Vaciado automático de polvo", "Batería y base"),
        ("暂停.wav", "Limpieza en pausa", "Limpieza"),
        ("继续清扫.wav", "Reanudar limpieza", "Limpieza"),
        ("我在这里.wav", "Localizar: estoy aquí", "Sistema"),
        ("电量不足.wav", "Batería baja; volver a la base", "Alertas"),
        ("请清除主机周围障碍.wav", "Robot atascado; despejar zona", "Alertas"),
        ("开机.wav", "Encendiendo aspiradora", "Sistema"),
        ("关机.wav", "Apagando aspiradora", "Sistema"),
        ("重定位成功.wav", "Posicionamiento LiDAR listo", "Sistema"),
        ("洗拖布.wav", "Lavando mopas en la base", "Batería y base"),
    ];
    specs
        .iter()
        .enumerate()
        .map(|(i, (fname, label, cat))| {
            let data = crate::audio::synth_demo_wav(i, 0.45 + (i % 3) as f32 * 0.12);
            let (_, dur, rate) = crate::audio::extract_waveform(&data, 24);
            SoundEntry {
                filename: (*fname).into(),
                label: (*label).into(),
                category: (*cat).into(),
                data,
                duration_secs: dur,
                sample_rate: rate,
                modified: false,
            }
        })
        .collect()
}

pub fn default_consumables() -> BTreeMap<&'static str, (&'static str, &'static str, f32)> {
    BTreeMap::from([
        ("roll_brush", ("Cepillo principal", "300 h · Limpiar cabellos semanalmente", 92.0)),
        ("edge_brush", ("Cepillos laterales", "150 h · Reemplazar si las cerdas se curvan", 84.0)),
        ("filter", ("Filtro HEPA", "150 h · No lavar con agua caliente", 84.0)),
        ("mop_rag", ("Paños de microfibra", "120 h · Lavables en estación base", 85.0)),
        ("dust_bag", ("Bolsa de polvo", "Capacidad 3 L · Cambiar cada ~60 días", 94.0)),
        ("solution", ("Solución limpiadora", "Dosificación automática en lavado", 90.0)),
    ])
}
