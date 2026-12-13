//! Native robot vacuum protocols: TCP 8086 telemetry/LiDAR map & UNIX domain socket IPC.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

pub const MAX_MESSAGE: usize = 2 * 1024 * 1024;
pub const MAX_CHUNK: usize = 65535;

#[derive(Clone, Debug)]
pub struct MapFrame {
    pub width: usize,
    pub height: usize,
    pub x_min: i32,
    pub y_min: i32,
    pub charger_x: i32,
    pub charger_y: i32,
    pub robot_x: i32,
    pub robot_y: i32,
    pub robot_angle: f32,
    pub battery: u8,
    pub wifi_rssi: i16,
    pub firmware_mode: u8,
    pub charger_connected: bool,
    pub firmware_version: String,
    pub beauty_grid: Vec<u8>,
    pub carpet_grid: Vec<u8>,
    pub route_points: Vec<(f32, f32)>,
}

impl MapFrame {
    /// Rich simulated home floorplan matching the 5-room LapiVac layout.
    pub fn demo() -> Self {
        let w = 120usize;
        let h = 110usize;
        let mut grid = vec![0u8; w * h];
        let mut carpet = vec![0u8; w * h];

        let mut fill_room = |x0: usize, y0: usize, x1: usize, y1: usize, id: u8| {
            for y in y0..=y1.min(h - 1) {
                for x in x0..=x1.min(w - 1) {
                    if x == x0 || x == x1 || y == y0 || y == y1 {
                        grid[y * w + x] = 1; // wall
                    } else {
                        grid[y * w + x] = id;
                    }
                }
            }
        };

        // 9=Estudio (top-left), 5=Living (mid-left), 6=Cocina (top-right), 7=Pasillo (mid-right), 8=Dormitorio (bottom-right)
        fill_room(8, 8, 34, 34, 9);    // Estudio
        fill_room(8, 34, 58, 96, 5);   // Living
        fill_room(58, 8, 110, 44, 6);  // Cocina
        fill_room(58, 44, 96, 62, 7);  // Pasillo
        fill_room(58, 62, 104, 102, 8);// Dormitorio

        // Open doorways between rooms
        for y in 33..=35 { for x in 20..=27 { grid[y * w + x] = 5; } }
        for x in 57..=59 { for y in 49..=56 { grid[y * w + x] = 7; } }
        for y in 43..=45 { for x in 72..=80 { grid[y * w + x] = 7; } }
        for y in 61..=63 { for x in 72..=80 { grid[y * w + x] = 8; } }

        // Carpet patch in Living
        for y in 52..72 {
            for x in 18..40 {
                carpet[y * w + x] = 1;
            }
        }

        // Boustrophedon cleaning trajectory inside Living
        let mut route = Vec::new();
        for (idx, row) in (40..=88).step_by(6).enumerate() {
            let y = row as f32;
            if idx % 2 == 0 {
                route.push((14.0, y));
                route.push((52.0, y));
            } else {
                route.push((52.0, y));
                route.push((14.0, y));
            }
        }

        Self {
            width: w,
            height: h,
            x_min: 600,
            y_min: 440,
            charger_x: 14,
            charger_y: 74,
            robot_x: 24,
            robot_y: 72,
            robot_angle: -0.25,
            battery: 92,
            wifi_rssi: -52,
            firmware_mode: 1,
            charger_connected: false,
            firmware_version: "2.6.117".into(),
            beauty_grid: grid,
            carpet_grid: carpet,
            route_points: route,
        }
    }
}

pub fn nav_mode_description(mode: u8, docked: bool) -> &'static str {
    if docked && matches!(mode, 0 | 7 | 28) {
        return "En base · Cargando";
    }
    match mode {
        0 => "En espera",
        1 => "Limpiando · Toda la casa",
        2 => "Mapeo rápido",
        5 => "Yendo al punto",
        6 => "Limpiando bordes",
        7 => "Volviendo a la base",
        23 => "En pausa",
        24 => "Detenido",
        25 => "Reanudando",
        28 => "En base",
        30 => "Lavando mopas",
        31 => "Vaciando polvo",
        32 => "Secando mopas",
        _ => "Activo",
    }
}

/// Custom firmware CRC32 (matches node_display's exact reflected-index table).
pub fn display_crc(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut value = ((i as u8).reverse_bits() as u32) << 24;
        for _ in 0..8 {
            if (value & 0x8000_0000) != 0 {
                value = (value << 1) ^ 0x04C1_1DB7;
            } else {
                value <<= 1;
            }
        }
        *slot = value;
    }
    let mut value = 0xFFFF_FFFFu32;
    for &b in data {
        let idx = (((value >> 24) as u8) ^ b) as usize;
        value = (value << 8) ^ table[idx];
    }
    value
}

pub fn build_outer_frame(inner: &[u8], kind: u8) -> Vec<u8> {
    let total = inner.len() as u32;
    let offset = 0u32;
    let size = inner.len() as u16;
    let mut buf = Vec::with_capacity(11 + inner.len() + 2);
    buf.push(kind);
    buf.extend_from_slice(&total.to_le_bytes());
    buf.extend_from_slice(&offset.to_le_bytes());
    buf.extend_from_slice(&size.to_le_bytes());
    buf.extend_from_slice(inner);
    let inner_sum: u32 = inner.iter().map(|&b| b as u32).sum();
    let checksum = ((kind as u32)
        .wrapping_add(total)
        .wrapping_add(offset)
        .wrapping_add(size as u32)
        .wrapping_add(inner_sum)
        & 0xFFFF) as u16;
    buf.extend_from_slice(&checksum.to_le_bytes());
    buf
}

pub fn build_mode_command(mode_byte: u8, x_abs: i32, y_abs: i32) -> Vec<u8> {
    let mut inner = Vec::new();
    inner.extend_from_slice(&8u32.to_le_bytes());
    match mode_byte {
        1 | 2 | 10 => {
            inner.extend_from_slice(&9u32.to_le_bytes());
            inner.push(mode_byte);
            inner.extend_from_slice(&0u32.to_le_bytes());
            inner.extend_from_slice(&0u32.to_le_bytes());
        }
        13 => {
            let xc = x_abs.clamp(0, 1279) as u16;
            let yc = y_abs.clamp(0, 1279) as u16;
            inner.extend_from_slice(&9u32.to_le_bytes());
            inner.push(13);
            inner.extend_from_slice(&xc.to_le_bytes());
            inner.extend_from_slice(&yc.to_le_bytes());
            inner.extend_from_slice(&0u32.to_le_bytes());
        }
        _ => {
            inner.extend_from_slice(&1u32.to_le_bytes());
            inner.push(mode_byte);
        }
    }
    build_outer_frame(&inner, 8)
}

pub fn build_manual_command(dir_code: u8) -> Vec<u8> {
    let mut inner = Vec::with_capacity(9);
    inner.extend_from_slice(&7u32.to_le_bytes());
    inner.extend_from_slice(&1u32.to_le_bytes());
    inner.push(dir_code.min(4));
    build_outer_frame(&inner, 8)
}

pub fn build_suction_command(level: u8) -> Vec<u8> {
    let mut inner = Vec::with_capacity(9);
    inner.extend_from_slice(&16u32.to_le_bytes());
    inner.extend_from_slice(&1u32.to_le_bytes());
    inner.push(level.min(4));
    build_outer_frame(&inner, 8)
}

/// Build raw UNIX domain socket datagram payload matching node_tuya's udp_uds.cpp.
pub fn build_uds_payload(msg_id: u32, args: &[i32]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(12 + args.len() * 4);
    buf.extend_from_slice(&msg_id.to_le_bytes());
    buf.extend_from_slice(&(args.len() as u32).to_le_bytes());
    for &a in args {
        buf.extend_from_slice(&a.to_le_bytes());
    }
    buf.extend_from_slice(&0u32.to_le_bytes());
    buf
}

/// Build 112-byte sockaddr_un header + UDS payload for the static ARM32 sender binary.
pub fn build_uds_datagram_job(port_id: u16, msg_id: u32, args: &[i32]) -> Vec<u8> {
    let mut buf = vec![0u8; 112];
    buf[0..2].copy_from_slice(&1u16.to_le_bytes()); // AF_UNIX = 1
    let path = format!("/tmp/uds{port_id}");
    let bytes = path.as_bytes();
    let len = bytes.len().min(107);
    buf[2..2 + len].copy_from_slice(&bytes[..len]);
    buf.extend_from_slice(&build_uds_payload(msg_id, args));
    buf
}

/// 188-byte dependency-free static ARM32 EABI Linux ELF that sends a UDS datagram from stdin.
pub fn arm32_uds_sender_elf() -> Vec<u8> {
    let insns: [u32; 26] = [
        0xE24D_DC01, 0xE28D_4010, 0xE3A0_0000, 0xE1A0_1004, 0xE3A0_20F0, 0xE3A0_7003,
        0xEF00_0000, 0xE250_5070, 0xDA00_000C, 0xE3A0_0001, 0xE3A0_1002, 0xE3A0_2000,
        0xE300_7119, 0xEF00_0000, 0xE284_1070, 0xE1A0_2005, 0xE3A0_3000, 0xE58D_4000,
        0xE3A0_606E, 0xE58D_6004, 0xE300_7122, 0xEF00_0000, 0xE270_0000, 0x43A0_0000,
        0xE3A0_7001, 0xEF00_0000,
    ];
    let mut code = Vec::with_capacity(insns.len() * 4);
    for w in insns {
        code.extend_from_slice(&w.to_le_bytes());
    }
    let vaddr = 0x0001_0000u32;
    let entry = vaddr + 84;
    let total_size = (84 + code.len()) as u32;
    let mut elf = Vec::with_capacity(total_size as usize);
    // ELF header (52 bytes)
    elf.extend_from_slice(&[
        0x7F, b'E', b'L', b'F', 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ]);
    elf.extend_from_slice(&2u16.to_le_bytes()); // ET_EXEC
    elf.extend_from_slice(&40u16.to_le_bytes()); // EM_ARM
    elf.extend_from_slice(&1u32.to_le_bytes()); // EV_CURRENT
    elf.extend_from_slice(&entry.to_le_bytes());
    elf.extend_from_slice(&52u32.to_le_bytes()); // phoff
    elf.extend_from_slice(&0u32.to_le_bytes());  // shoff
    elf.extend_from_slice(&0x0500_0200u32.to_le_bytes()); // EF_ARM_EABI_VER5
    elf.extend_from_slice(&52u16.to_le_bytes()); // ehsize
    elf.extend_from_slice(&32u16.to_le_bytes()); // phentsize
    elf.extend_from_slice(&1u16.to_le_bytes());  // phnum
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    // Program header (32 bytes)
    elf.extend_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    elf.extend_from_slice(&0u32.to_le_bytes()); // offset
    elf.extend_from_slice(&vaddr.to_le_bytes());
    elf.extend_from_slice(&vaddr.to_le_bytes());
    elf.extend_from_slice(&total_size.to_le_bytes());
    elf.extend_from_slice(&total_size.to_le_bytes());
    elf.extend_from_slice(&5u32.to_le_bytes()); // PF_R | PF_X
    elf.extend_from_slice(&0x1000u32.to_le_bytes());
    elf.extend_from_slice(&code);
    elf
}

/// Send an outgoing TCP 8086 command frame to a private LAN IP.
pub fn send_display_command(host: &str, frame: &[u8]) -> Result<(), String> {
    let ip: Ipv4Addr = host
        .parse()
        .map_err(|_| "La IP del robot no es una IPv4 válida.".to_string())?;
    if !ip.is_private() && !ip.is_link_local() {
        return Err("Solo se permiten IPs de red local.".into());
    }
    let addr = SocketAddr::from((ip, 8086));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(2500))
        .map_err(|e| format!("No se pudo conectar al puerto 8086: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(160)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut drain = [0u8; 2048];
    let _ = stream.read(&mut drain);
    stream
        .write_all(frame)
        .map_err(|e| format!("Error enviando trama al puerto 8086: {e}"))?;
    let _ = stream.flush();
    std::thread::sleep(Duration::from_millis(100));
    Ok(())
}

/// Read basic telemetry (battery, wifi_rssi, firmware_mode) passively from TCP 8086.
pub fn read_display_telemetry(host: &str) -> Result<(u8, i16, u8), String> {
    let ip: Ipv4Addr = host.parse().map_err(|_| "IPv4 inválida".to_string())?;
    if !ip.is_private() && !ip.is_link_local() {
        return Err("Solo se permiten IPs locales.".into());
    }
    let addr = SocketAddr::from((ip, 8086));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|e| format!("Puerto 8086 inaccesible: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let deadline = Instant::now() + Duration::from_secs(3);

    let mut msg: Vec<u8> = Vec::new();
    let mut expected_total = 0usize;

    while Instant::now() < deadline {
        let mut hdr = [0u8; 11];
        stream.read_exact(&mut hdr).map_err(|e| e.to_string())?;
        let kind = hdr[0];
        let total = u32::from_le_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        let offset = u32::from_le_bytes([hdr[5], hdr[6], hdr[7], hdr[8]]) as usize;
        let size = u16::from_le_bytes([hdr[9], hdr[10]]) as usize;
        if size == 0 || size > MAX_CHUNK || total > MAX_MESSAGE || offset + size > total {
            return Err("Cabecera de telemetría inválida.".into());
        }
        let mut chunk = vec![0u8; size];
        stream.read_exact(&mut chunk).map_err(|e| e.to_string())?;
        let mut chk_bytes = [0u8; 2];
        stream.read_exact(&mut chk_bytes).map_err(|e| e.to_string())?;
        if kind != 13 {
            continue;
        }
        if offset == 0 {
            msg = vec![0u8; total];
            expected_total = total;
        }
        if expected_total != total {
            return Err("Fragmento de telemetría inconsistente.".into());
        }
        msg[offset..offset + size].copy_from_slice(&chunk);
        if offset + size == total {
            if msg.len() < 116 {
                return Err("Trama 8086 demasiado corta.".into());
            }
            let rssi = i16::from_le_bytes([msg[0x48], msg[0x49]]);
            let mode = msg[0x4C];
            let battery = msg[0x50];
            return Ok((battery, rssi, mode));
        }
    }
    Err("Tiempo de espera agotado en puerto 8086.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_firmware_vector() {
        assert_eq!(display_crc(b"123456789"), 0x5A74_7C2B);
    }

    #[test]
    fn arm32_elf_header_is_188_bytes() {
        let elf = arm32_uds_sender_elf();
        assert_eq!(&elf[..4], b"\x7fELF");
        assert_eq!(elf.len(), 188);
    }

    #[test]
    fn uds_payload_layout() {
        let p = build_uds_payload(14004, &[1, 230, 230]);
        assert_eq!(p.len(), 24);
        assert_eq!(u32::from_le_bytes([p[0], p[1], p[2], p[3]]), 14004);
        assert_eq!(u32::from_le_bytes([p[4], p[5], p[6], p[7]]), 3);
    }
}
