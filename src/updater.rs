//! Automatic update checker and SHA-256 verified Windows self-updater for LapiVac.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "GonzaCass/LapiVac";
pub const LATEST_RELEASE_API: &str = "https://api.github.com/repos/GonzaCass/LapiVac/releases/latest";
pub const RELEASES_URL: &str = "https://github.com/GonzaCass/LapiVac/releases";

#[derive(Clone, Debug)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub notes: String,
    pub asset_name: String,
    pub asset_url: String,
    pub checksums_url: String,
}

impl UpdateInfo {
    pub fn is_newer(&self) -> bool {
        is_newer_version(&self.latest_version, &self.current_version)
    }
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: Option<String>,
    body: Option<String>,
    assets: Option<Vec<GhAsset>>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

pub fn parse_version(tag: &str) -> Vec<u32> {
    let trimmed = tag.trim().trim_start_matches(['v', 'V']);
    let main_part = trimmed.split('-').next().unwrap_or("");
    let nums: Vec<u32> = main_part
        .split('.')
        .filter_map(|p| p.parse::<u32>().ok())
        .collect();
    if nums.is_empty() { vec![0] } else { nums }
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let mut a = parse_version(latest);
    let mut b = parse_version(current);
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a > b
}

pub fn check_for_updates() -> Result<UpdateInfo, String> {
    let resp = ureq::get(LATEST_RELEASE_API)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", &format!("LapiVac/{APP_VERSION}"))
        .timeout(std::time::Duration::from_secs(6))
        .call()
        .map_err(|e| format!("No se pudo consultar GitHub: {e}"))?;
    let rel: GhRelease = resp
        .into_json()
        .map_err(|e| format!("Respuesta inválida de GitHub: {e}"))?;

    let mut asset_name = String::new();
    let mut asset_url = String::new();
    let mut checksums_url = String::new();
    for asset in rel.assets.unwrap_or_default() {
        if !asset.browser_download_url.starts_with("https://") {
            continue;
        }
        let lower = asset.name.to_lowercase();
        if (lower.ends_with(".exe") || lower.ends_with("-windows-x64.zip")) && asset_url.is_empty() {
            asset_name = asset.name;
            asset_url = asset.browser_download_url;
        } else if lower == "sha256sums.txt" {
            checksums_url = asset.browser_download_url;
        }
    }

    Ok(UpdateInfo {
        current_version: APP_VERSION.to_string(),
        latest_version: rel.tag_name.trim_start_matches(['v', 'V']).to_string(),
        release_url: rel.html_url.unwrap_or_else(|| RELEASES_URL.to_string()),
        notes: rel.body.unwrap_or_default(),
        asset_name,
        asset_url,
        checksums_url,
    })
}

pub fn parse_sha256sums(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if let (Some(hash), Some(name)) = (parts.next(), parts.next()) {
            if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
                map.insert(name.trim_start_matches('*').to_string(), hash.to_lowercase());
            }
        }
    }
    map
}

pub fn verify_sha256(path: &Path, expected_hex: &str) -> Result<(), String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let actual = hex::encode(hasher.finalize());
    if actual != expected_hex.to_lowercase() {
        return Err("La verificación SHA-256 del paquete descargado falló.".into());
    }
    Ok(())
}

pub fn download_and_launch_update(info: &UpdateInfo) -> Result<(), String> {
    if !info.asset_url.starts_with("https://") {
        return Err("Esta publicación no tiene un binario descargable.".into());
    }
    let stage = std::env::temp_dir().join(format!("lapivac-update-{}", std::process::id()));
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    let downloaded = stage.join(&info.asset_name);

    let resp = ureq::get(&info.asset_url)
        .set("User-Agent", &format!("LapiVac/{APP_VERSION}"))
        .timeout(std::time::Duration::from_secs(60))
        .call()
        .map_err(|e| format!("Error descargando actualización: {e}"))?;
    let mut out = fs::File::create(&downloaded).map_err(|e| e.to_string())?;
    std::io::copy(&mut resp.into_reader(), &mut out).map_err(|e| e.to_string())?;

    if info.checksums_url.starts_with("https://") {
        if let Ok(resp) = ureq::get(&info.checksums_url)
            .set("User-Agent", &format!("LapiVac/{APP_VERSION}"))
            .timeout(std::time::Duration::from_secs(15))
            .call()
        {
            if let Ok(text) = resp.into_string() {
                let sums = parse_sha256sums(&text);
                if let Some(expected) = sums.get(&info.asset_name) {
                    verify_sha256(&downloaded, expected)?;
                }
            }
        }
    }

    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new_exe: PathBuf = if info.asset_name.to_lowercase().ends_with(".exe") {
        downloaded
    } else {
        let extract_dir = stage.join("extracted");
        fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;
        let file = fs::File::open(&downloaded).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        archive.extract(&extract_dir).map_err(|e| e.to_string())?;
        extract_dir.join("LapiVac.exe")
    };

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pid = std::process::id();
        let script = stage.join("apply_update.cmd");
        let cmd_body = format!(
            "@echo off\r\n\
            :wait\r\n\
            tasklist /FI \"PID eq {pid}\" 2>NUL | find \"{pid}\" >NUL\r\n\
            if not errorlevel 1 (timeout /t 1 /nobreak >NUL & goto wait)\r\n\
            copy /Y \"{}\" \"{}\" >NUL\r\n\
            start \"\" \"{}\"\r\n\
            rmdir /S /Q \"{}\" >NUL 2>&1\r\n",
            new_exe.display(),
            current_exe.display(),
            current_exe.display(),
            stage.display()
        );
        fs::write(&script, cmd_body).map_err(|e| e.to_string())?;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        std::process::Command::new("cmd.exe")
            .args(["/c", &script.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_works() {
        assert!(is_newer_version("v0.6.0", "0.5.0"));
        assert!(!is_newer_version("v0.5.0", "0.5.0"));
        assert!(!is_newer_version("0.4.9", "0.5.0"));
    }

    #[test]
    fn sha256sums_parser_works() {
        let h = "a".repeat(64);
        let parsed = parse_sha256sums(&format!("{h}  LapiVac.exe\n"));
        assert_eq!(parsed.get("LapiVac.exe").map(String::as_str), Some(h.as_str()));
    }
}
