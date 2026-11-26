//! Smaller launcher services: game news, config file editing and disk usage.

use crate::catalog::sanitize;
use crate::net::Net;
use crate::paths::Paths;
use crate::store::Profile;
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

// ---- News ------------------------------------------------------------------

const NEWS_ROOT: &str = "https://launchercontent.mojang.com";
const NEWS_LIMIT: usize = 8;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NewsItem {
    pub title: String,
    pub kind: String,
    pub image: String,
    pub summary: String,
    pub path: String,
    pub date: String,
}

fn parse_news(json: &Value) -> Vec<NewsItem> {
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    json["entries"].as_array().into_iter().flatten().take(NEWS_LIMIT).map(|e| NewsItem {
        title: text(e, "title"),
        kind: text(e, "type"),
        image: format!("{NEWS_ROOT}{}", e["image"]["url"].as_str().unwrap_or("")),
        summary: text(e, "shortText"),
        path: text(e, "contentPath"),
        date: text(e, "date"),
    }).collect()
}

/// Patch notes from Mojang's launcher feed; the last copy keeps the panel filled offline.
pub async fn news(net: &Net, paths: &Paths) -> Result<Vec<NewsItem>> {
    let cache = paths.meta().join("news.json");
    let json = match net.json::<Value>(&format!("{NEWS_ROOT}/v2/javaPatchNotes.json")).await {
        Ok(json) => {
            std::fs::create_dir_all(paths.meta())?;
            std::fs::write(&cache, serde_json::to_vec(&json)?)?;
            json
        }
        Err(e) => serde_json::from_slice(&std::fs::read(&cache).map_err(|_| e)?)?,
    };
    Ok(parse_news(&json))
}

fn valid_news_path(path: &str) -> bool {
    path.starts_with("javaPatchNotes/")
        && path.ends_with(".json")
        && !path.contains("..")
        && path.chars().all(|c| c.is_ascii_alphanumeric() || "/-_.".contains(c))
}

pub async fn read_news(net: &Net, path: &str) -> Result<String> {
    if !valid_news_path(path) {
        bail!("geçersiz haber adresi");
    }
    let json: Value = net.json(&format!("{NEWS_ROOT}/v2/{path}")).await?;
    Ok(sanitize(json["body"].as_str().unwrap_or("")))
}

// ---- Config files ----------------------------------------------------------

const CONFIG_ROOTS: [&str; 2] = ["config", "defaultconfigs"];
const ROOT_FILES: [&str; 3] = ["options.txt", "optionsof.txt", "optionsshaders.txt"];
const TEXT_TYPES: [&str; 10] = ["txt", "json", "json5", "toml", "cfg", "conf", "properties", "yml", "yaml", "snbt"];
const MAX_EDITABLE: u64 = 1024 * 1024;
const MAX_LISTED: usize = 3000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFile {
    pub path: String,
    pub size: u64,
    pub at: u64,
}

fn is_text_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| TEXT_TYPES.contains(&e.to_ascii_lowercase().as_str()))
}

fn entry_for(root: &Path, path: &Path) -> Option<ConfigFile> {
    let meta = std::fs::metadata(path).ok()?;
    Some(ConfigFile {
        path: path.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/"),
        size: meta.len(),
        at: meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs(),
    })
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<ConfigFile>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if out.len() >= MAX_LISTED {
            return;
        }
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            walk(root, &path, out);
        } else if is_text_file(&path) && entry.metadata().is_ok_and(|m| m.len() <= MAX_EDITABLE) {
            out.extend(entry_for(root, &path));
        }
    }
}

pub fn list_configs(instance: &Path) -> Vec<ConfigFile> {
    let mut out: Vec<ConfigFile> = ROOT_FILES.iter().filter_map(|f| entry_for(instance, &instance.join(f))).collect();
    let pinned = out.len();
    for root in CONFIG_ROOTS {
        walk(instance, &instance.join(root), &mut out);
    }
    out[pinned..].sort_by_key(|f| f.path.to_lowercase());
    out
}

/// Only text files inside the known config locations can be opened or written.
fn config_path(instance: &Path, relative: &str) -> Result<PathBuf> {
    let rel = Path::new(relative);
    let normal = rel.components().all(|c| matches!(c, Component::Normal(_)));
    let first = rel.components().next().and_then(|c| c.as_os_str().to_str()).unwrap_or("");
    let allowed = ROOT_FILES.contains(&relative) || CONFIG_ROOTS.contains(&first);
    if !normal || !allowed || !is_text_file(rel) {
        return Err(anyhow!("Bu dosya düzenlenemez"));
    }
    Ok(instance.join(rel))
}

pub fn read_config(instance: &Path, relative: &str) -> Result<String> {
    let path = config_path(instance, relative)?;
    if std::fs::metadata(&path)?.len() > MAX_EDITABLE {
        bail!("Dosya düzenlemek için çok büyük");
    }
    Ok(String::from_utf8_lossy(&std::fs::read(path)?).into_owned())
}

/// Keeps the previous contents next to the file, so a bad edit can be undone by hand.
pub fn write_config(instance: &Path, relative: &str, text: &str) -> Result<()> {
    let path = config_path(instance, relative)?;
    let mut backup = path.clone().into_os_string();
    backup.push(".bak");
    std::fs::copy(&path, backup)?;
    let mut partial = path.clone().into_os_string();
    partial.push(".part");
    std::fs::write(&partial, text)?;
    std::fs::rename(partial, path)?;
    Ok(())
}

// ---- Disk usage ------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Storage {
    pub profiles: u64,
    pub game: u64,
    pub assets: u64,
    pub java: u64,
    pub unused: u64,
    pub unused_count: usize,
}

pub fn folder_size(path: &Path) -> u64 {
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => folder_size(&e.path()),
            _ => e.metadata().map(|m| m.len()).unwrap_or(0),
        })
        .sum()
}

/// A version folder belongs to a profile if it is its game version or carries its loader version.
fn is_used(name: &str, profiles: &[Profile]) -> bool {
    profiles.iter().any(|p| {
        name == p.version || p.loader_version.as_deref().is_some_and(|l| name.contains(l))
    })
}

fn unused_folders(paths: &Paths, profiles: &[Profile]) -> Vec<PathBuf> {
    [paths.versions(), paths.root.join("natives")]
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| !is_used(&e.file_name().to_string_lossy(), profiles))
        .map(|e| e.path())
        .collect()
}

pub fn storage(paths: &Paths, profiles: &[Profile]) -> Storage {
    let unused = unused_folders(paths, profiles);
    Storage {
        profiles: folder_size(&paths.root.join("instances")),
        game: folder_size(&paths.versions()) + folder_size(&paths.libraries()) + folder_size(&paths.root.join("natives")),
        assets: folder_size(&paths.assets()),
        java: folder_size(&paths.java()),
        unused: unused.iter().map(|p| folder_size(p)).sum(),
        unused_count: unused.len(),
    }
}

/// Removes game versions no profile uses; they download again if ever needed.
pub fn clean_unused(paths: &Paths, profiles: &[Profile]) -> Result<u64> {
    let mut freed = 0;
    for dir in unused_folders(paths, profiles) {
        let size = folder_size(&dir);
        std::fs::remove_dir_all(dir)?;
        freed += size;
    }
    Ok(freed)
}

// ---- Wallpaper --------------------------------------------------------------

const MAX_WALLPAPER: usize = 40 * 1024 * 1024;

pub fn image_kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

pub fn set_wallpaper(paths: &Paths, source: &Path) -> Result<()> {
    let bytes = std::fs::read(source)?;
    if bytes.len() > MAX_WALLPAPER {
        bail!("Görsel çok büyük, en fazla 40 MB olabilir");
    }
    if image_kind(&bytes).is_none() {
        bail!("Bu dosya bir görsel değil");
    }
    std::fs::create_dir_all(paths.meta())?;
    std::fs::write(paths.meta().join("wallpaper"), bytes)?;
    Ok(())
}

/// Stores a profile picture under its content hash and returns the profile's icon value for it.
pub fn save_profile_icon(paths: &Paths, ext: &str, bytes: &[u8]) -> Result<String> {
    use sha1::{Digest as _, Sha1};
    if image_kind(bytes).is_none() || !matches!(ext, "png" | "jpg" | "webp" | "gif") {
        bail!("Bu dosya bir görsel değil");
    }
    let name = format!("{}.{ext}", &hex::encode(Sha1::digest(bytes))[..20]);
    let dir = paths.meta().join("icons");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(&name), bytes)?;
    Ok(format!("img:{name}"))
}

/// A stored profile picture: `<20 hex>.<ext>`.
pub fn profile_icon(paths: &Paths, name: &str) -> Option<(Vec<u8>, &'static str)> {
    let (stem, ext) = name.split_once('.')?;
    if stem.len() != 20 || !stem.chars().all(|c| c.is_ascii_hexdigit()) || !matches!(ext, "png" | "jpg" | "webp" | "gif") {
        return None;
    }
    let bytes = std::fs::read(paths.meta().join("icons").join(name)).ok()?;
    let kind = image_kind(&bytes)?;
    Some((bytes, kind))
}

// ---- Installed Java --------------------------------------------------------

const JAVA_FOLDERS: [&str; 7] = ["Java", "Eclipse Adoptium", "Zulu", "Microsoft", "BellSoft", "Amazon Corretto", "Semeru"];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaInstall {
    pub path: String,
    pub version: String,
    pub vendor: String,
}

/// The major version: "1.8.0_402" is 8, "21.0.2" is 21.
fn java_major(version: &str) -> u32 {
    let mut parts = version.split(['.', '_', '-']).filter_map(|p| p.parse::<u32>().ok());
    match parts.next() {
        Some(1) => parts.next().unwrap_or(1),
        Some(major) => major,
        None => 0,
    }
}

/// JDKs and JREs describe themselves in a `release` file, so nothing has to be run.
fn read_java(home: &Path) -> Option<JavaInstall> {
    let exe = home.join("bin").join("java.exe");
    if !exe.exists() {
        return None;
    }
    let text = std::fs::read_to_string(home.join("release")).ok()?;
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .map(|v| v.trim().trim_matches('"').to_string())
    };
    Some(JavaInstall {
        path: exe.to_string_lossy().into_owned(),
        version: field("JAVA_VERSION")?,
        vendor: field("IMPLEMENTOR").unwrap_or_default(),
    })
}

fn scan_java(homes: Vec<PathBuf>, parents: Vec<PathBuf>) -> Vec<JavaInstall> {
    let children = parents
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten())
        .map(|e| e.path());
    let mut found: Vec<JavaInstall> = homes.into_iter().chain(children).filter_map(|home| read_java(&home)).collect();
    found.sort_by(|a, b| java_major(&b.version).cmp(&java_major(&a.version)).then_with(|| a.path.cmp(&b.path)));
    found.dedup_by(|a, b| a.path.eq_ignore_ascii_case(&b.path));
    found
}

pub fn find_java() -> Vec<JavaInstall> {
    let homes = std::env::var_os("JAVA_HOME").map(PathBuf::from).into_iter().collect();
    let parents = ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .flat_map(|root| JAVA_FOLDERS.map(|folder| Path::new(&root).join(folder)))
        .collect();
    scan_java(homes, parents)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Loader;

    fn fake_java(dir: &Path, version: &str) {
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin/java.exe"), b"").unwrap();
        std::fs::write(dir.join("release"), format!("IMPLEMENTOR=\"Acme\"\nJAVA_VERSION=\"{version}\"\n")).unwrap();
    }

    #[test]
    fn only_real_images_become_wallpapers() {
        assert_eq!(image_kind(b"\x89PNG\r\n"), Some("image/png"));
        assert_eq!(image_kind(b"RIFFabcdWEBPVP8"), Some("image/webp"));
        assert_eq!(image_kind(b"MZ\x90\x00"), None);

        let root = temp();
        let paths = Paths { root: root.clone() };
        let (good, bad) = (root.join("a.png"), root.join("a.exe"));
        std::fs::write(&good, b"\x89PNG\r\n").unwrap();
        std::fs::write(&bad, b"MZ").unwrap();
        assert!(set_wallpaper(&paths, &bad).is_err());
        set_wallpaper(&paths, &good).unwrap();
        assert!(paths.meta().join("wallpaper").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn java_versions_are_read_and_newest_comes_first() {
        let root = temp();
        fake_java(&root.join("jdk8"), "1.8.0_402");
        fake_java(&root.join("jdk21"), "21.0.2");
        std::fs::create_dir_all(root.join("not-java")).unwrap();
        let found = scan_java(vec![root.join("jdk21")], vec![root.clone()]);
        let versions: Vec<&str> = found.iter().map(|j| j.version.as_str()).collect();
        assert_eq!(versions, vec!["21.0.2", "1.8.0_402"]);
        assert_eq!(found[1].vendor, "Acme");
        std::fs::remove_dir_all(root).unwrap();
    }

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keykus-extras-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn news_entries_get_full_image_addresses() {
        let json = serde_json::json!({ "entries": [{ "title": "T", "type": "release", "image": { "url": "/v2/images/a.jpg" }, "contentPath": "javaPatchNotes/a.json", "date": "d", "shortText": "s" }] });
        let items = parse_news(&json);
        assert_eq!(items[0].image, "https://launchercontent.mojang.com/v2/images/a.jpg");
        assert_eq!(items[0].kind, "release");
    }

    #[test]
    fn news_paths_are_restricted() {
        assert!(valid_news_path("javaPatchNotes/26-4-snapshot-7.json"));
        assert!(!valid_news_path("javaPatchNotes/../../secret.json"));
        assert!(!valid_news_path("other/a.json"));
    }

    #[test]
    fn config_paths_stay_inside_known_folders() {
        let root = Path::new("I");
        assert!(config_path(root, "options.txt").is_ok());
        assert!(config_path(root, "config/sodium-options.json").is_ok());
        assert!(config_path(root, "config/a/b.toml").is_ok());
        assert!(config_path(root, "mods/a.jar").is_err());
        assert!(config_path(root, "config/../mods/x.toml").is_err());
        assert!(config_path(root, "config/run.exe").is_err());
        assert!(config_path(root, "servers.dat").is_err());
    }

    #[test]
    fn writing_a_config_keeps_a_backup() {
        let dir = temp();
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(dir.join("config/a.toml"), "old").unwrap();
        write_config(&dir, "config/a.toml", "new").unwrap();
        assert_eq!(read_config(&dir, "config/a.toml").unwrap(), "new");
        assert_eq!(std::fs::read_to_string(dir.join("config/a.toml.bak")).unwrap(), "old");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn config_list_finds_options_and_nested_text_files() {
        let dir = temp();
        std::fs::create_dir_all(dir.join("config/sub")).unwrap();
        std::fs::write(dir.join("options.txt"), "x").unwrap();
        std::fs::write(dir.join("config/sub/b.json"), "{}").unwrap();
        std::fs::write(dir.join("config/skip.png"), "x").unwrap();
        let list = list_configs(&dir);
        let names: Vec<&str> = list.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, vec!["options.txt", "config/sub/b.json"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_folders_no_profile_uses_are_unused() {
        let root = temp();
        for name in ["1.21.1", "fabric-loader-0.16.10-1.21.1", "1.8.9", "fabric-loader-0.15.0-1.20.1"] {
            std::fs::create_dir_all(root.join("versions").join(name)).unwrap();
            std::fs::write(root.join("versions").join(name).join("f"), [0u8; 10]).unwrap();
        }
        let paths = Paths { root: root.clone() };
        let profiles = vec![Profile { version: "1.21.1".into(), loader: Loader::Fabric, loader_version: Some("0.16.10".into()), ..Default::default() }];
        let info = storage(&paths, &profiles);
        assert_eq!((info.unused, info.unused_count), (20, 2));
        assert_eq!(clean_unused(&paths, &profiles).unwrap(), 20);
        assert!(root.join("versions/1.21.1").exists());
        assert!(root.join("versions/fabric-loader-0.16.10-1.21.1").exists());
        assert!(!root.join("versions/1.8.9").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
