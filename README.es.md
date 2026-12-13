<p align="center">
  <img src="assets/lapivac.png" width="96" height="96" alt="Ícono retrobit de LapiVac" />
</p>

<h1 align="center">LapiVac</h1>

<p align="center">
  <a href="README.md">🇬🇧 English</a> &nbsp;·&nbsp; <strong>🇪🇸 Español</strong>
</p>

**Centro de control nativo en Rust para aspiradoras robot — mapa LiDAR 2D en vivo, conducción manual con `W A S D`, mantenimiento, voces personalizadas y actualizaciones automáticas con SHA-256, 100% local y sin nube.**

Reconstruido desde cero en **Rust (`eframe`/`egui` acelerado por GPU + SSH puro `russh` + audio nativo `rodio`)** en un único ejecutable liviano de ~10 MB para Windows (`LapiVac.exe`), arranque instantáneo e interfaz minimalista oscura y clara.

---

## Captura de pantalla

![LapiVac — Mapa 2D LiDAR y Consola de Control](docs/screenshots/lapivac-main.png)

---

## Características principales

- **Un único ejecutable nativo de ~10 MB (`LapiVac.exe`)**: sin Python, sin Electron y sin dependencias externas.
- **Mapa LiDAR 2D en vivo**: habitaciones diferenciadas por color, recorrido de limpieza luminoso, base de carga, cono LiDAR, pin coral de envío a un punto y controles flotantes de zoom y capas.
- **Conducción manual (`W A S D` + Espacio)**: maneja el robot desde el panel táctil en pantalla o directamente desde el teclado por IPC local SSH (`/tmp/uds40702`, `/tmp/uds40601`) y TCP `8086`.
- **Detección automática en red local (`/24`)**: busca aspiradoras con SSH en tu Wi-Fi local y verifica la huella SSH.
- **Mantenimiento y estación base**: barras de vida útil de cepillos, filtro HEPA, paños, bolsa de polvo y solución limpiadora, más automatizaciones.
- **Voces y audio nativo**: explora avisos, visualiza la forma de onda PCM en vivo, reproduce en PC (`rodio`) o en el robot (`aplay`) y reemplaza audios con backup local SHA-256.
- **Actualizaciones automáticas**: consulta GitHub Releases al abrir, verifica SHA-256 y actualiza `LapiVac.exe` en un clic.

---

## Uso rápido (Windows)

1. Descarga **`LapiVac.exe`** desde [Releases](https://github.com/GonzaCass/LapiVac/releases).
2. Abre **`LapiVac.exe`** (o `LapiVac.exe --demo` para probar el modo demostración interactivo sin conectar un robot).
3. Pulsa **Buscar en mi red** o escribe la IP local de tu aspiradora para conectar.

## Compilar desde el código fuente

Requiere Rust 1.85+:

```powershell
cargo test
cargo build --release
.\target\release\LapiVac.exe --demo
```

## Licencia

[Licencia MIT](LICENSE) · [English version (README.md)](README.md)
