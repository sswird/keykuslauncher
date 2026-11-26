//! Bedrock Edition: the copy the Microsoft Store installed. It's found, opened and timed, never downloaded.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::Engine;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::store::{now_secs, Session};
use crate::{App, R};

const PACKAGE: &str = "Microsoft.MinecraftUWP";
const FAMILY: &str = "Microsoft.MinecraftUWP_8wekyb3d8bbwe";
const STORE_PAGE: &str = "ms-windows-store://pdp/?ProductId=9NBLGGH2JHXJ";
const EXE: &str = "Minecraft.Windows.exe";
/// History entries for Bedrock use this in place of a profile id.
pub const PROFILE_ID: &str = "bedrock";
const NO_WINDOW: u32 = 0x0800_0000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    installed: bool,
    version: String,
    running: bool,
    worlds_dir: Option<String>,
    screenshots_dir: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct World {
    folder: String,
    name: String,
    icon: Option<String>,
    last_played: u64,
    size: u64,
    shared: bool,
}

fn command(program: &str) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(NO_WINDOW);
    }
    c
}

/// "1.26.6301.0" is how the Store writes 1.26.63.
fn game_version(package: &str) -> String {
    let parts: Vec<u32> = package.split('.').filter_map(|p| p.parse().ok()).collect();
    match parts.as_slice() {
        [a, b, c, ..] if *c >= 100 => format!("{a}.{b}.{}", c / 100),
        [a, b, c, ..] => format!("{a}.{b}.{c}"),
        _ => package.to_string(),
    }
}

/// Asking Windows takes a PowerShell start, so the answer is kept for a few minutes.
fn installed_version() -> Option<String> {
    static CACHE: std::sync::Mutex<Option<(Instant, Option<String>)>> = std::sync::Mutex::new(None);
    if let Some((at, v)) = CACHE.lock().unwrap().as_ref() {
        if at.elapsed() < Duration::from_secs(300) {
            return v.clone();
        }
    }
    let v = query_version();
    *CACHE.lock().unwrap() = Some((Instant::now(), v.clone()));
    v
}

fn query_version() -> Option<String> {
    let out = command("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &format!("(Get-AppxPackage -Name {PACKAGE}).Version")])
        .output()
        .ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then(|| game_version(&v))
}

fn roaming() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("Minecraft Bedrock"))
}

/// Folders that hold worlds: each signed-in user's, the shared one, and the old Store build's.
fn world_roots() -> Vec<(PathBuf, bool)> {
    let mut out = Vec::new();
    if let Some(users) = roaming().map(|r| r.join("Users")) {
        for entry in std::fs::read_dir(&users).into_iter().flatten().flatten() {
            let shared = entry.file_name() == "Shared";
            let dir = entry.path().join("games").join("com.mojang").join("minecraftWorlds");
            if dir.is_dir() {
                out.push((dir, shared));
            }
        }
    }
    if let Some(local) = dirs::data_local_dir() {
        let old = local.join("Packages").join(FAMILY).join("LocalState").join("games").join("com.mojang").join("minecraftWorlds");
        if old.is_dir() {
            out.push((old, false));
        }
    }
    // A user's own folder before the shared one, so "open folder" lands where new worlds go.
    out.sort_by_key(|(_, shared)| *shared);
    out
}

fn screenshots_dir() -> Option<PathBuf> {
    let users = roaming()?.join("Users");
    std::fs::read_dir(users).ok()?.flatten().map(|e| e.path().join("games").join("com.mojang").join("Screenshots")).find(|p| p.is_dir())
}

fn running() -> bool {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    let found = sys.processes_by_exact_name(EXE.as_ref()).next().is_some();
    found
}

fn dir_size(path: &Path) -> u64 {
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            _ => e.metadata().map(|m| m.len()).unwrap_or(0),
        })
        .sum()
}

fn modified(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

fn open(target: impl AsRef<std::ffi::OsStr>) -> R<()> {
    std::process::Command::new("explorer").arg(target).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn bedrock_info() -> R<Info> {
    tauri::async_runtime::spawn_blocking(|| {
        let version = installed_version();
        Info {
            installed: version.is_some(),
            version: version.unwrap_or_default(),
            running: running(),
            worlds_dir: world_roots().first().map(|(p, _)| p.to_string_lossy().into_owned()),
            screenshots_dir: screenshots_dir().map(|p| p.to_string_lossy().into_owned()),
        }
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn bedrock_worlds(sizes: Option<bool>) -> R<Vec<World>> {
    // Walking a large world folder takes seconds; the backdrop only needs the newest picture.
    let sizes = sizes.unwrap_or(true);
    tauri::async_runtime::spawn_blocking(move || {
        let mut out = Vec::new();
        for (root, shared) in world_roots() {
            for entry in std::fs::read_dir(&root).into_iter().flatten().flatten() {
                let dir = entry.path();
                if !dir.join("level.dat").is_file() {
                    continue;
                }
                let name = std::fs::read_to_string(dir.join("levelname.txt")).map(|s| s.trim().to_string()).unwrap_or_default();
                let icon = std::fs::read(dir.join("world_icon.jpeg"))
                    .ok()
                    .filter(|b| b.len() < 600_000)
                    .map(|b| format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(b)));
                out.push(World {
                    folder: dir.to_string_lossy().into_owned(),
                    name: if name.is_empty() { entry.file_name().to_string_lossy().into_owned() } else { name },
                    icon,
                    last_played: modified(&dir.join("level.dat")),
                    size: if sizes { dir_size(&dir) } else { 0 },
                    shared,
                });
            }
        }
        out.sort_by_key(|w| std::cmp::Reverse(w.last_played));
        out
    })
    .await
    .map_err(|e| e.to_string())
}

/// Opens the game through its URI, then times the session from the process appearing to it closing.
#[tauri::command]
pub fn bedrock_play(app: AppHandle) -> R<()> {
    let already = running();
    open("minecraft:")?;
    if already {
        return Ok(());
    }
    std::thread::spawn(move || {
        let wait = Instant::now();
        while !running() {
            if wait.elapsed() > Duration::from_secs(120) {
                let _ = app.emit("bedrock-state", "stopped");
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        let _ = app.emit("bedrock-state", "running");
        let started = Instant::now();
        while running() {
            std::thread::sleep(Duration::from_secs(5));
        }
        let seconds = started.elapsed().as_secs();
        let state: State<'_, App> = app.state();
        let _ = state.write(|d| {
            d.bedrock.seconds += seconds;
            d.bedrock.last_played = now_secs();
            d.push_session(Session { profile_id: PROFILE_ID.to_string(), at: now_secs() - seconds, seconds, outcome: "ok".to_string(), code: None });
        });
        let _ = app.emit("bedrock-state", "stopped");
    });
    Ok(())
}

#[tauri::command]
pub fn bedrock_open(what: String, folder: Option<String>) -> R<()> {
    match what.as_str() {
        "store" => open(STORE_PAGE),
        "worlds" => open(world_roots().first().map(|(p, _)| p.clone()).ok_or("Dünya klasörü bulunamadı")?),
        "screenshots" => open(screenshots_dir().ok_or("Henüz ekran görüntüsü yok")?),
        "world" => {
            // Only folders inside a known worlds folder.
            let path = PathBuf::from(folder.ok_or("Dünya seçilmedi")?);
            if !world_roots().iter().any(|(root, _)| path.parent() == Some(root.as_path())) {
                return Err("Bu bir Bedrock dünyası değil".into());
            }
            open(path)
        }
        _ => Err("Bilinmeyen klasör".into()),
    }
}

/// Hands .mcworld / .mcpack / .mcaddon files to the game, which imports them itself.
#[tauri::command]
pub async fn bedrock_import() -> R<u32> {
    let Some(files) = rfd::AsyncFileDialog::new()
        .set_title("Bedrock dünyası ya da paketi seç")
        .add_filter("Bedrock", &["mcworld", "mcpack", "mcaddon", "mctemplate"])
        .pick_files()
        .await
    else {
        return Ok(0);
    };
    for f in &files {
        open(f.path())?;
    }
    Ok(files.len() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_version_reads_as_game_version() {
        assert_eq!(game_version("1.26.6301.0"), "1.26.63");
        assert_eq!(game_version("1.21.5102.0"), "1.21.51");
        assert_eq!(game_version("1.20.15.0"), "1.20.15");
    }
}
