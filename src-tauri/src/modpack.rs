//! Modpacks: Modrinth `.mrpack` and CurseForge `.zip`, in and out.

use crate::catalog;
use crate::mods::{self, Entry};
use crate::net::{stage, Download, Net, Report};
use crate::store::{Loader, PackRef, Source};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest as _, Sha1};
use sha2::Sha512;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use zip::ZipArchive;

const STATE_FILE: &str = ".keykus-pack.json";

/// The hosts Modrinth allows inside packs, plus CurseForge's CDN which older packs used.
const MRPACK_HOSTS: [&str; 6] = [
    "cdn.modrinth.com",
    "github.com",
    "raw.githubusercontent.com",
    "gitlab.com",
    "edge.forgecdn.net",
    "mediafilez.forgecdn.net",
];

#[derive(Deserialize)]
struct MrIndex {
    #[serde(rename = "versionId", default)]
    version_id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    files: Vec<MrFile>,
    #[serde(default)]
    dependencies: HashMap<String, String>,
}

#[derive(Deserialize)]
struct MrFile {
    path: String,
    #[serde(default)]
    hashes: HashMap<String, String>,
    #[serde(default)]
    env: Option<HashMap<String, String>>,
    #[serde(default)]
    downloads: Vec<String>,
    #[serde(rename = "fileSize", default)]
    file_size: u64,
}

#[derive(Deserialize)]
struct CfManifest {
    minecraft: CfMinecraft,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    files: Vec<CfFile>,
    #[serde(default)]
    overrides: Option<String>,
}

#[derive(Deserialize)]
struct CfMinecraft {
    version: String,
    #[serde(rename = "modLoaders", default)]
    mod_loaders: Vec<CfLoader>,
}

#[derive(Deserialize)]
struct CfLoader {
    id: String,
    #[serde(default)]
    primary: bool,
}

#[derive(Deserialize)]
struct CfFile {
    #[serde(rename = "projectID")]
    project: u64,
    #[serde(rename = "fileID")]
    file: u64,
    #[serde(default = "default_true")]
    required: bool,
}

fn default_true() -> bool {
    true
}

enum Manifest {
    Modrinth(MrIndex),
    CurseForge(CfManifest),
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Blocked {
    pub title: String,
    pub file: String,
    pub url: String,
}

struct Plan {
    name: String,
    version_name: String,
    game: String,
    loader: Loader,
    loader_version: Option<String>,
    downloads: Vec<Download>,
    rel_files: Vec<String>,
    overrides: Vec<String>,
    entries: Vec<(String, Entry)>,
    blocked: Vec<Blocked>,
    warnings: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub name: String,
    pub version_name: String,
    pub game: String,
    pub loader: Loader,
    pub loader_version: Option<String>,
    pub blocked: Vec<Blocked>,
    pub warnings: Vec<String>,
}

/// A pack is someone else's file; none of its paths may leave the instance folder.
fn safe_relative(path: &str) -> Option<PathBuf> {
    let unified = path.replace('\\', "/");
    if unified.is_empty() || unified.contains(':') {
        return None;
    }
    let p = PathBuf::from(&unified);
    p.components().all(|c| matches!(c, Component::Normal(_))).then_some(p)
}

fn read_manifest(archive: &Path) -> Result<Manifest> {
    let mut zip = ZipArchive::new(File::open(archive)?).context("modpack dosyası açılamadı")?;
    let read = |zip: &mut ZipArchive<File>, name: &str| -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut zip.by_name(name).ok()?, &mut bytes).ok()?;
        Some(bytes)
    };
    if let Some(bytes) = read(&mut zip, "modrinth.index.json") {
        return Ok(Manifest::Modrinth(serde_json::from_slice(&bytes).context("modrinth.index.json bozuk")?));
    }
    if let Some(bytes) = read(&mut zip, "manifest.json") {
        return Ok(Manifest::CurseForge(serde_json::from_slice(&bytes).context("manifest.json bozuk")?));
    }
    bail!("Bu dosya bir modpack değil")
}

/// NeoForge's only 1.20.1 line uses `<game>-<version>` coordinates.
fn normalize_neo(game: &str, version: String) -> String {
    if game == "1.20.1" && !version.starts_with("1.20.1-") {
        format!("1.20.1-{version}")
    } else {
        version
    }
}

fn host_allowed(url: &str) -> bool {
    reqwest::Url::parse(url)
        .ok()
        .filter(|u| u.scheme() == "https")
        .and_then(|u| u.host_str().map(|h| MRPACK_HOSTS.contains(&h)))
        .unwrap_or(false)
}

fn plan_modrinth(index: MrIndex, instance: &Path) -> Result<Plan> {
    let game = index.dependencies.get("minecraft").cloned().ok_or_else(|| anyhow!("Modpack oyun sürümünü belirtmiyor"))?;
    let dep = |k: &str| index.dependencies.get(k).cloned();
    let (loader, loader_version) = if let Some(v) = dep("fabric-loader") {
        (Loader::Fabric, Some(v))
    } else if let Some(v) = dep("quilt-loader") {
        (Loader::Quilt, Some(v))
    } else if let Some(v) = dep("neoforge") {
        (Loader::NeoForge, Some(normalize_neo(&game, v)))
    } else if let Some(v) = dep("forge") {
        (Loader::Forge, Some(v))
    } else {
        (Loader::Vanilla, None)
    };

    let mut downloads = Vec::new();
    let mut rel_files = Vec::new();
    let mut warnings = Vec::new();
    for file in index.files {
        let client_side = file.env.as_ref().and_then(|e| e.get("client")).map(String::as_str);
        if client_side == Some("unsupported") {
            continue;
        }
        let Some(rel) = safe_relative(&file.path) else {
            bail!("Modpack güvensiz bir dosya yolu içeriyor: {}", file.path);
        };
        let Some(url) = file.downloads.iter().find(|u| host_allowed(u)) else {
            warnings.push(format!("{} güvenilmeyen bir adresten indirileceği için atlandı", file.path));
            continue;
        };
        rel_files.push(rel.to_string_lossy().replace('\\', "/"));
        downloads.push(Download {
            url: url.clone(),
            path: instance.join(&rel),
            sha1: file.hashes.get("sha1").cloned(),
            size: Some(file.file_size).filter(|s| *s > 0),
        });
    }

    Ok(Plan {
        name: index.name,
        version_name: index.version_id,
        game,
        loader,
        loader_version,
        downloads,
        rel_files,
        overrides: vec!["overrides".to_string(), "client-overrides".to_string()],
        entries: Vec::new(),
        blocked: Vec::new(),
        warnings,
    })
}

fn parse_cf_loader(id: &str, game: &str) -> Option<(Loader, Option<String>)> {
    let (name, version) = id.split_once('-')?;
    let version = version.to_string();
    match name {
        "forge" => Some((Loader::Forge, Some(version))),
        "neoforge" => Some((Loader::NeoForge, Some(normalize_neo(game, version)))),
        "fabric" => Some((Loader::Fabric, Some(version))),
        "quilt" => Some((Loader::Quilt, Some(version))),
        _ => None,
    }
}

async fn plan_curseforge(net: &Net, cf_key: &str, m: CfManifest, instance: &Path) -> Result<Plan> {
    let game = m.minecraft.version.clone();
    let primary = m.minecraft.mod_loaders.iter().find(|l| l.primary).or(m.minecraft.mod_loaders.first());
    let (loader, loader_version) = primary
        .and_then(|l| parse_cf_loader(&l.id, &game))
        .unwrap_or((Loader::Vanilla, None));

    let wanted: Vec<&CfFile> = m.files.iter().filter(|f| f.required).collect();
    let file_ids: Vec<u64> = wanted.iter().map(|f| f.file).collect();
    let mod_ids: Vec<u64> = wanted.iter().map(|f| f.project).collect();
    let files = catalog::cf_batch(net, cf_key, "/v1/mods/files", "fileIds", &file_ids).await?;
    let projects = catalog::cf_batch(net, cf_key, "/v1/mods", "modIds", &mod_ids).await?;
    let project_by_id: HashMap<u64, &Value> = projects.iter().filter_map(|p| Some((p["id"].as_u64()?, p))).collect();

    let mut plan = Plan {
        name: m.name,
        version_name: m.version,
        game,
        loader,
        loader_version,
        downloads: Vec::new(),
        rel_files: Vec::new(),
        overrides: vec![m.overrides.unwrap_or_else(|| "overrides".to_string())],
        entries: Vec::new(),
        blocked: Vec::new(),
        warnings: Vec::new(),
    };

    for f in &files {
        let mod_id = f["modId"].as_u64().unwrap_or(0);
        let project = project_by_id.get(&mod_id).copied().unwrap_or(&Value::Null);
        let title = project["name"].as_str().unwrap_or("").to_string();
        let file_name = f["fileName"].as_str().unwrap_or("").to_string();
        let folder = match project["classId"].as_u64() {
            Some(12) => "resourcepacks",
            Some(6552) => "shaderpacks",
            _ => "mods",
        };
        let Some(rel) = safe_relative(&format!("{folder}/{file_name}")) else {
            bail!("Modpack güvensiz bir dosya yolu içeriyor: {file_name}");
        };

        let Some(url) = f["downloadUrl"].as_str() else {
            let site = project["links"]["websiteUrl"].as_str().unwrap_or("");
            let id = f["id"].as_u64().unwrap_or(0);
            plan.blocked.push(Blocked { title, file: file_name, url: format!("{site}/files/{id}") });
            continue;
        };
        if !catalog::allowed_download(Source::CurseForge, url) {
            plan.warnings.push(format!("{file_name} güvenilmeyen bir adresten indirileceği için atlandı"));
            continue;
        }

        let sha1 = f["hashes"].as_array().into_iter().flatten()
            .find(|h| h["algo"] == 1)
            .and_then(|h| h["value"].as_str().map(str::to_string));
        plan.rel_files.push(rel.to_string_lossy().replace('\\', "/"));
        plan.downloads.push(Download {
            url: url.to_string(),
            path: instance.join(&rel),
            sha1,
            size: f["fileLength"].as_u64().filter(|s| *s > 0),
        });
        if folder == "mods" {
            plan.entries.push((mods::index_key(Source::CurseForge, &mod_id.to_string()), Entry {
                source: Source::CurseForge,
                project: mod_id.to_string(),
                version: f["id"].as_u64().unwrap_or(0).to_string(),
                file: file_name,
                title,
                slug: project["slug"].as_str().unwrap_or("").to_string(),
                icon: project["logo"]["thumbnailUrl"].as_str().unwrap_or("").to_string(),
            }));
        }
    }
    Ok(plan)
}

/// A player's own settings must survive a pack update.
const KEEP_ON_UPDATE: [&str; 2] = ["options.txt", "servers.dat"];

fn extract_overrides(archive: &Path, prefixes: &[String], instance: &Path, updating: bool) -> Result<()> {
    let mut zip = ZipArchive::new(File::open(archive)?)?;
    for prefix in prefixes {
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let Some(name) = entry.enclosed_name() else { continue };
            let Ok(rel) = name.strip_prefix(prefix) else { continue };
            if entry.is_dir() || rel.as_os_str().is_empty() {
                continue;
            }
            let target = instance.join(rel);
            if updating && target.exists() && KEEP_ON_UPDATE.iter().any(|k| rel == Path::new(k)) {
                continue;
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::io::copy(&mut entry, &mut File::create(&target)?)?;
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Default)]
struct PackState {
    files: Vec<String>,
}

fn read_state(instance: &Path) -> PackState {
    std::fs::read(instance.join(STATE_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Installs (or updates, if the instance already holds this pack's files) from a local archive.
pub async fn install(net: &Net, cf_key: &str, archive: &Path, instance: &Path, report: &Report) -> Result<Installed> {
    stage(report, "Modpack okunuyor");
    let path = archive.to_path_buf();
    let manifest = tokio::task::spawn_blocking(move || read_manifest(&path)).await??;
    let plan = match manifest {
        Manifest::Modrinth(index) => plan_modrinth(index, instance)?,
        Manifest::CurseForge(m) => plan_curseforge(net, cf_key, m, instance).await?,
    };

    tokio::fs::create_dir_all(instance).await?;
    // Everything is fetched before anything old is touched, so a failed download changes nothing.
    net.download_all(plan.downloads.clone(), report, false).await?;

    stage(report, "Dosyalar yerleştiriliyor");
    let old = read_state(instance);
    let updating = !old.files.is_empty();
    let current: HashSet<&String> = plan.rel_files.iter().collect();
    for gone in old.files.iter().filter(|f| !current.contains(f)) {
        if let Some(rel) = safe_relative(gone) {
            let _ = tokio::fs::remove_file(instance.join(rel)).await;
        }
    }

    let (from, prefixes, to) = (archive.to_path_buf(), plan.overrides.clone(), instance.to_path_buf());
    tokio::task::spawn_blocking(move || extract_overrides(&from, &prefixes, &to, updating)).await??;

    let state = PackState { files: plan.rel_files.clone() };
    tokio::fs::write(instance.join(STATE_FILE), serde_json::to_vec_pretty(&state)?).await?;

    if !plan.entries.is_empty() {
        let dir = instance.join("mods");
        let mut index = mods::read_index(&dir);
        index.extend(plan.entries);
        mods::write_index(&dir, &index)?;
    }

    Ok(Installed {
        name: plan.name,
        version_name: plan.version_name,
        game: plan.game,
        loader: plan.loader,
        loader_version: plan.loader_version,
        blocked: plan.blocked,
        warnings: plan.warnings,
    })
}

// ---- Export ----------------------------------------------------------------

/// What's part of a shareable pack besides the content folders.
const EXPORT_DIRS: [&str; 4] = ["config", "defaultconfigs", "kubejs", "scripts"];
const EXPORT_FILES: [&str; 1] = ["options.txt"];
const CONTENT_DIRS: [&str; 3] = ["mods", "resourcepacks", "shaderpacks"];

pub struct ExportInfo {
    pub name: String,
    pub game: String,
    pub loader: Loader,
    pub loader_version: Option<String>,
}

struct LocalFile {
    rel: String,
    sha1: String,
    sha512: String,
    size: u64,
}

fn hash_content_files(instance: &Path) -> Vec<LocalFile> {
    let mut out = Vec::new();
    for dir in CONTENT_DIRS {
        for entry in std::fs::read_dir(instance.join(dir)).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !(name.ends_with(".jar") || name.ends_with(".zip")) {
                continue;
            }
            let Ok(bytes) = std::fs::read(entry.path()) else { continue };
            out.push(LocalFile {
                rel: format!("{dir}/{name}"),
                sha1: hex::encode(Sha1::digest(&bytes)),
                sha512: hex::encode(Sha512::digest(&bytes)),
                size: bytes.len() as u64,
            });
        }
    }
    out
}

fn add_tree(zip: &mut zip::ZipWriter<File>, root: &Path, dir: &Path, prefix: &str, options: zip::write::SimpleFileOptions) -> Result<()> {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            add_tree(zip, root, &path, prefix, options)?;
        } else {
            let rel = path.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
            zip.start_file(format!("{prefix}/{rel}"), options)?;
            std::io::copy(&mut File::open(&path)?, zip)?;
        }
    }
    Ok(())
}

fn loader_dependency(loader: Loader) -> Option<&'static str> {
    match loader {
        Loader::Fabric => Some("fabric-loader"),
        Loader::Quilt => Some("quilt-loader"),
        Loader::Forge => Some("forge"),
        Loader::NeoForge => Some("neoforge"),
        Loader::Vanilla => None,
    }
}

/// Writes a `.mrpack`. Files Modrinth knows go in by link; anything else is bundled.
/// Returns (linked, bundled) counts.
pub async fn export(net: &Net, instance: &Path, target: &Path, info: ExportInfo) -> Result<(usize, usize)> {
    let dir = instance.to_path_buf();
    let files = tokio::task::spawn_blocking(move || hash_content_files(&dir)).await?;
    let hashes: Vec<String> = files.iter().map(|f| f.sha1.clone()).collect();
    let known = catalog::lookup_hashes(net, &hashes).await.unwrap_or_default();

    let mut linked = Vec::new();
    let mut bundled = Vec::new();
    for f in files {
        match known.get(&f.sha1) {
            Some(k) => linked.push(serde_json::json!({
                "path": f.rel,
                "hashes": { "sha1": f.sha1, "sha512": if k.sha512.is_empty() { f.sha512 } else { k.sha512.clone() } },
                "env": { "client": "required", "server": "optional" },
                "downloads": [k.url],
                "fileSize": f.size,
            })),
            None => bundled.push(f.rel),
        }
    }
    let counts = (linked.len(), bundled.len());

    let mut dependencies = serde_json::Map::new();
    dependencies.insert("minecraft".into(), Value::String(info.game.clone()));
    if let (Some(key), Some(version)) = (loader_dependency(info.loader), &info.loader_version) {
        // Our 1.20.1 NeoForge coordinate is an internal detail; packs carry the bare version.
        let bare = version.strip_prefix("1.20.1-").unwrap_or(version);
        dependencies.insert(key.into(), Value::String(bare.to_string()));
    }
    let index = serde_json::json!({
        "formatVersion": 1,
        "game": "minecraft",
        "versionId": "1.0.0",
        "name": info.name,
        "files": linked,
        "dependencies": dependencies,
    });

    let (instance, target) = (instance.to_path_buf(), target.to_path_buf());
    tokio::task::spawn_blocking(move || -> Result<()> {
        let mut zip = zip::ZipWriter::new(File::create(&target)?);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(true);
        zip.start_file("modrinth.index.json", options)?;
        zip.write_all(&serde_json::to_vec_pretty(&index)?)?;
        for rel in &bundled {
            zip.start_file(format!("overrides/{rel}"), options)?;
            std::io::copy(&mut File::open(instance.join(rel))?, &mut zip)?;
        }
        for dir in EXPORT_DIRS {
            add_tree(&mut zip, &instance, &instance.join(dir), "overrides", options)?;
        }
        for file in EXPORT_FILES {
            let path = instance.join(file);
            if path.exists() {
                zip.start_file(format!("overrides/{file}"), options)?;
                std::io::copy(&mut File::open(path)?, &mut zip)?;
            }
        }
        zip.finish()?;
        Ok(())
    })
    .await??;
    Ok(counts)
}

// ---- CurseForge export ----------------------------------------------------

/// `fabric-0.16.9`, `neoforge-21.1.77`: what a CurseForge manifest calls the loader.
fn cf_loader_id(loader: Loader, version: Option<&str>, game: &str) -> Option<String> {
    let name = match loader {
        Loader::Fabric => "fabric",
        Loader::Quilt => "quilt",
        Loader::Forge => "forge",
        Loader::NeoForge => "neoforge",
        Loader::Vanilla => return None,
    };
    let version = version?;
    let bare = version.strip_prefix(&format!("{game}-")).unwrap_or(version);
    Some(format!("{name}-{bare}"))
}

/// Writes a CurseForge `.zip`. Files installed from CurseForge go in by id; anything else is bundled.
/// Returns (linked, bundled) counts.
pub fn export_curseforge(instance: &Path, target: &Path, info: &ExportInfo) -> Result<(usize, usize)> {
    let mut linked = Vec::new();
    let mut bundled = Vec::new();
    for dir in CONTENT_DIRS {
        let folder = instance.join(dir);
        let index = mods::read_index(&folder);
        let by_file: HashMap<&str, &Entry> = index.values().map(|e| (e.file.as_str(), e)).collect();
        let mut names: Vec<String> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".jar") || n.ends_with(".zip"))
            .collect();
        names.sort();
        for name in names {
            let ids = by_file
                .get(name.as_str())
                .filter(|e| e.source == Source::CurseForge)
                .and_then(|e| Some((e.project.parse::<u64>().ok()?, e.version.parse::<u64>().ok()?)));
            match ids {
                Some((project, file)) => linked.push(serde_json::json!({ "projectID": project, "fileID": file, "required": true })),
                None => bundled.push(format!("{dir}/{name}")),
            }
        }
    }
    let counts = (linked.len(), bundled.len());
    let loaders: Vec<Value> = cf_loader_id(info.loader, info.loader_version.as_deref(), &info.game)
        .map(|id| serde_json::json!({ "id": id, "primary": true }))
        .into_iter()
        .collect();
    let manifest = serde_json::json!({
        "minecraft": { "version": info.game, "modLoaders": loaders },
        "manifestType": "minecraftModpack",
        "manifestVersion": 1,
        "name": info.name,
        "version": "1.0.0",
        "author": "",
        "files": linked,
        "overrides": "overrides",
    });

    let mut zip = zip::ZipWriter::new(File::create(target)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    zip.start_file("manifest.json", options)?;
    zip.write_all(&serde_json::to_vec_pretty(&manifest)?)?;
    for rel in &bundled {
        zip.start_file(format!("overrides/{rel}"), options)?;
        std::io::copy(&mut File::open(instance.join(rel))?, &mut zip)?;
    }
    for dir in EXPORT_DIRS {
        add_tree(&mut zip, instance, &instance.join(dir), "overrides", options)?;
    }
    for file in EXPORT_FILES {
        let path = instance.join(file);
        if path.exists() {
            zip.start_file(format!("overrides/{file}"), options)?;
            std::io::copy(&mut File::open(path)?, &mut zip)?;
        }
    }
    zip.finish()?;
    Ok(counts)
}

// ---- Full backups ----------------------------------------------------------

const BACKUP_FILE: &str = "keykus-profile.json";
const BACKUP_FORMAT: u32 = 1;
/// Regenerated by the game or the launcher, or only useful on this computer.
const BACKUP_SKIP_TOP: [&str; 7] = ["logs", "crash-reports", "backups", ".fabric", ".cache", "resources", "debug"];
const BACKUP_SKIP_ANY: [&str; 2] = [".keykus-old", "session.lock"];

/// The parts of a profile that travel with a backup. Commands, Java paths and environment
/// variables stay behind: they run on whoever's computer the backup is opened.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupProfile {
    pub name: String,
    pub version: String,
    pub loader: Loader,
    pub loader_version: Option<String>,
    pub memory_mb: u32,
    pub icon: String,
    pub jvm_args: String,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub group: String,
    pub notes: String,
    pub join_server: String,
    pub pack: Option<PackRef>,
    pub play_seconds: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupHeader {
    format: u32,
    profile: BackupProfile,
    /// File name inside the zip of the profile's own picture, when it has one.
    #[serde(default)]
    icon_file: Option<String>,
}

pub struct BackupOptions {
    pub worlds: bool,
    pub screenshots: bool,
}

fn backup_tree(zip: &mut zip::ZipWriter<File>, root: &Path, dir: &Path, opts: &BackupOptions, options: zip::write::SimpleFileOptions, count: &mut usize) -> Result<()> {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let rel = path.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
        let name = entry.file_name().to_string_lossy().into_owned();
        let top = rel.split('/').next().unwrap_or("");
        if dir == root && (BACKUP_SKIP_TOP.contains(&top) || (top == "saves" && !opts.worlds) || (top == "screenshots" && !opts.screenshots)) {
            continue;
        }
        if BACKUP_SKIP_ANY.contains(&name.as_str()) || name.ends_with(".tmp") {
            continue;
        }
        if entry.file_type()?.is_dir() {
            backup_tree(zip, root, &path, opts, options, count)?;
        } else {
            zip.start_file(format!("files/{rel}"), options)?;
            std::io::copy(&mut File::open(&path)?, zip)?;
            *count += 1;
        }
    }
    Ok(())
}

/// Everything needed to get the profile back on another computer, in one zip. Returns the file count.
pub fn export_backup(instance: &Path, target: &Path, profile: &BackupProfile, icon: Option<(&str, &[u8])>, opts: &BackupOptions) -> Result<usize> {
    let mut zip = zip::ZipWriter::new(File::create(target)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let header = BackupHeader {
        format: BACKUP_FORMAT,
        profile: profile.clone(),
        icon_file: icon.map(|(ext, _)| format!("icon.{ext}")),
    };
    zip.start_file(BACKUP_FILE, options)?;
    zip.write_all(&serde_json::to_vec_pretty(&header)?)?;
    if let Some((ext, bytes)) = icon {
        zip.start_file(format!("icon.{ext}"), options)?;
        zip.write_all(bytes)?;
    }
    let mut count = 0;
    backup_tree(&mut zip, instance, instance, opts, options, &mut count)?;
    zip.finish()?;
    Ok(count)
}

pub fn is_backup(archive: &Path) -> bool {
    File::open(archive)
        .ok()
        .and_then(|f| ZipArchive::new(f).ok())
        .is_some_and(|mut z| z.by_name(BACKUP_FILE).is_ok())
}

pub struct Restored {
    pub profile: BackupProfile,
    /// The picture's extension and bytes.
    pub icon: Option<(String, Vec<u8>)>,
}

/// Unpacks a backup made by `export_backup` into an empty instance folder.
pub fn restore_backup(archive: &Path, instance: &Path, report: &Report) -> Result<Restored> {
    let mut zip = ZipArchive::new(File::open(archive)?).context("yedek açılamadı")?;
    let header: BackupHeader = {
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut zip.by_name(BACKUP_FILE).context("Bu dosya bir Keykus yedeği değil")?, &mut bytes)?;
        serde_json::from_slice(&bytes).context("yedek bilgisi bozuk")?
    };
    if header.format > BACKUP_FORMAT {
        bail!("Bu yedek launcher'ın daha yeni bir sürümüyle yapılmış");
    }
    let icon = match &header.icon_file {
        Some(name) if !name.contains('/') && !name.contains('\\') => {
            let mut bytes = Vec::new();
            match zip.by_name(name) {
                Ok(mut f) => {
                    std::io::Read::read_to_end(&mut f, &mut bytes)?;
                    let ext = name.rsplit('.').next().unwrap_or("png").to_string();
                    Some((ext, bytes))
                }
                Err(_) => None,
            }
        }
        _ => None,
    };
    std::fs::create_dir_all(instance)?;
    let total = zip.len() as u64;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(path) = entry.enclosed_name() else { continue };
        let Ok(rel) = path.strip_prefix("files") else { continue };
        if entry.is_dir() || rel.as_os_str().is_empty() {
            continue;
        }
        let target = instance.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::io::copy(&mut entry, &mut File::create(&target)?)?;
        if i % 50 == 0 {
            report(crate::net::Progress { stage: "Yedek açılıyor".to_string(), done: i as u64, total, speed: 0 });
        }
    }
    stage(report, "Yedek açıldı");
    Ok(Restored { profile: header.profile, icon })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curseforge_export_links_known_files_and_bundles_the_rest() {
        let dir = std::env::temp_dir().join(format!("keykus-cfx-{}", crate::store::new_id()));
        let instance = dir.join("i");
        std::fs::create_dir_all(instance.join("mods")).unwrap();
        std::fs::create_dir_all(instance.join("config")).unwrap();
        std::fs::write(instance.join("mods").join("jei.jar"), b"jar").unwrap();
        std::fs::write(instance.join("mods").join("own.jar"), b"jar2").unwrap();
        std::fs::write(instance.join("mods").join("off.jar.disabled"), b"x").unwrap();
        std::fs::write(instance.join("config").join("jei.toml"), b"a=1").unwrap();
        std::fs::write(instance.join("options.txt"), b"fov:0.0").unwrap();
        let mut index = mods::Index::new();
        index.insert("curseforge:238222".into(), Entry { source: Source::CurseForge, project: "238222".into(), version: "5101366".into(), file: "jei.jar".into(), ..Default::default() });
        mods::write_index(&instance.join("mods"), &index).unwrap();

        let target = dir.join("out.zip");
        let info = ExportInfo { name: "Paket".into(), game: "1.20.1".into(), loader: Loader::NeoForge, loader_version: Some("1.20.1-47.1.106".into()) };
        assert_eq!(export_curseforge(&instance, &target, &info).unwrap(), (1, 1));

        let Manifest::CurseForge(m) = read_manifest(&target).unwrap() else { panic!("not a CurseForge pack") };
        assert_eq!(m.minecraft.version, "1.20.1");
        assert_eq!(m.minecraft.mod_loaders[0].id, "neoforge-47.1.106");
        assert_eq!(parse_cf_loader(&m.minecraft.mod_loaders[0].id, "1.20.1"), Some((Loader::NeoForge, Some("1.20.1-47.1.106".into()))));
        assert_eq!((m.files[0].project, m.files[0].file), (238222, 5101366));
        let mut zip = ZipArchive::new(File::open(&target).unwrap()).unwrap();
        assert!(zip.by_name("overrides/mods/own.jar").is_ok());
        assert!(zip.by_name("overrides/config/jei.toml").is_ok());
        assert!(zip.by_name("overrides/options.txt").is_ok());
        assert!(zip.by_name("overrides/mods/jei.jar").is_err());
        assert!(zip.by_name("overrides/mods/off.jar.disabled").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backups_round_trip_without_logs_or_commands() {
        let dir = std::env::temp_dir().join(format!("keykus-bak-{}", crate::store::new_id()));
        let instance = dir.join("i");
        for d in ["mods/.keykus-old", "saves/W/region", "logs", "screenshots", "config"] {
            std::fs::create_dir_all(instance.join(d)).unwrap();
        }
        std::fs::write(instance.join("mods").join("a.jar"), b"jar").unwrap();
        std::fs::write(instance.join("mods").join(".keykus-old").join("old.jar"), b"old").unwrap();
        std::fs::write(instance.join("saves").join("W").join("level.dat"), b"lvl").unwrap();
        std::fs::write(instance.join("saves").join("W").join("session.lock"), b"x").unwrap();
        std::fs::write(instance.join("saves").join("W").join("region").join("r.0.0.mca"), b"r").unwrap();
        std::fs::write(instance.join("logs").join("latest.log"), b"log").unwrap();
        std::fs::write(instance.join("screenshots").join("s.png"), b"png").unwrap();
        std::fs::write(instance.join("config").join("c.json"), b"{}").unwrap();
        std::fs::write(instance.join("options.txt"), b"fov:0.5").unwrap();

        let profile = BackupProfile { name: "Kale".into(), version: "1.21.1".into(), loader: Loader::Fabric, loader_version: Some("0.16.9".into()), memory_mb: 4096, play_seconds: 3600, ..Default::default() };
        let target = dir.join("kale.keykus.zip");
        let n = export_backup(&instance, &target, &profile, Some(("png", b"icon")), &BackupOptions { worlds: true, screenshots: false }).unwrap();
        assert_eq!(n, 5);
        assert!(is_backup(&target));
        assert!(read_manifest(&target).is_err());

        let restored_dir = dir.join("r");
        let report: Report = std::sync::Arc::new(|_| {});
        let restored = restore_backup(&target, &restored_dir, &report).unwrap();
        assert_eq!(restored.profile.name, "Kale");
        assert_eq!(restored.profile.memory_mb, 4096);
        assert_eq!(restored.icon, Some(("png".to_string(), b"icon".to_vec())));
        assert_eq!(std::fs::read(restored_dir.join("saves/W/region/r.0.0.mca")).unwrap(), b"r");
        assert_eq!(std::fs::read(restored_dir.join("options.txt")).unwrap(), b"fov:0.5");
        assert!(restored_dir.join("mods/a.jar").exists());
        assert!(!restored_dir.join("mods/.keykus-old").exists());
        assert!(!restored_dir.join("logs").exists());
        assert!(!restored_dir.join("screenshots").exists());
        assert!(!restored_dir.join("saves/W/session.lock").exists());

        let no_worlds = dir.join("lite.zip");
        assert_eq!(export_backup(&instance, &no_worlds, &profile, None, &BackupOptions { worlds: false, screenshots: true }).unwrap(), 4);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_backup_cannot_write_outside_its_folder() {
        let dir = std::env::temp_dir().join(format!("keykus-bak2-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("evil.zip");
        {
            let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            zip.start_file(BACKUP_FILE, o).unwrap();
            zip.write_all(br#"{"format":1,"profile":{"name":"x","preLaunch":"calc"}}"#).unwrap();
            zip.start_file("files/../../escape.txt", o).unwrap();
            zip.write_all(b"no").unwrap();
            zip.start_file("files/ok.txt", o).unwrap();
            zip.write_all(b"yes").unwrap();
            zip.finish().unwrap();
        }
        let report: Report = std::sync::Arc::new(|_| {});
        let restored = restore_backup(&archive, &dir.join("i"), &report).unwrap();
        assert_eq!(restored.profile.name, "x");
        assert!(dir.join("i").join("ok.txt").exists());
        assert!(!dir.join("escape.txt").exists());
        assert!(!dir.parent().unwrap().join("escape.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn index(json: Value) -> MrIndex {
        serde_json::from_value(json).unwrap()
    }

    fn base(files: Value) -> Value {
        serde_json::json!({
            "formatVersion": 1, "game": "minecraft", "versionId": "1.0", "name": "P",
            "dependencies": { "minecraft": "1.21.1", "fabric-loader": "0.16.0" },
            "files": files,
        })
    }

    fn file(path: &str, url: &str, env: Option<Value>) -> Value {
        let mut f = serde_json::json!({ "path": path, "hashes": { "sha1": "a", "sha512": "b" }, "downloads": [url], "fileSize": 5 });
        if let Some(e) = env {
            f["env"] = e;
        }
        f
    }

    #[test]
    fn modrinth_plan_reads_loader_and_files() {
        let plan = plan_modrinth(index(base(serde_json::json!([file("mods/a.jar", "https://cdn.modrinth.com/a.jar", None)]))), Path::new("I")).unwrap();
        assert_eq!(plan.game, "1.21.1");
        assert_eq!(plan.loader, Loader::Fabric);
        assert_eq!(plan.loader_version.as_deref(), Some("0.16.0"));
        assert_eq!(plan.rel_files, vec!["mods/a.jar"]);
    }

    #[test]
    fn server_only_files_are_skipped() {
        let plan = plan_modrinth(index(base(serde_json::json!([
            file("mods/a.jar", "https://cdn.modrinth.com/a.jar", Some(serde_json::json!({"client":"unsupported","server":"required"})))
        ]))), Path::new("I")).unwrap();
        assert!(plan.downloads.is_empty());
    }

    #[test]
    fn unsafe_paths_stop_the_install() {
        for bad in ["../evil.jar", "C:/evil.jar", "/evil.jar", "mods/../../evil.jar", "..\\evil.jar"] {
            let idx = index(base(serde_json::json!([file(bad, "https://cdn.modrinth.com/a.jar", None)])));
            assert!(plan_modrinth(idx, Path::new("I")).is_err(), "{bad} was accepted");
        }
    }

    #[test]
    fn unknown_hosts_are_skipped_with_a_warning() {
        let plan = plan_modrinth(index(base(serde_json::json!([file("mods/a.jar", "https://evil.example/a.jar", None)]))), Path::new("I")).unwrap();
        assert!(plan.downloads.is_empty());
        assert_eq!(plan.warnings.len(), 1);
    }

    #[test]
    fn neoforge_1_20_1_gets_the_coordinate_prefix() {
        let mut json = base(serde_json::json!([]));
        json["dependencies"] = serde_json::json!({ "minecraft": "1.20.1", "neoforge": "47.1.106" });
        let plan = plan_modrinth(index(json), Path::new("I")).unwrap();
        assert_eq!(plan.loader_version.as_deref(), Some("1.20.1-47.1.106"));
    }

    #[test]
    fn curseforge_loader_ids() {
        assert_eq!(parse_cf_loader("forge-47.2.0", "1.20.1"), Some((Loader::Forge, Some("47.2.0".to_string()))));
        assert_eq!(parse_cf_loader("neoforge-21.1.1", "1.21.1"), Some((Loader::NeoForge, Some("21.1.1".to_string()))));
        assert_eq!(parse_cf_loader("fabric-0.15.7", "1.20.1"), Some((Loader::Fabric, Some("0.15.7".to_string()))));
        assert_eq!(parse_cf_loader("bukkit-1", "1.20.1"), None);
    }

    #[test]
    fn overrides_extract_and_keep_player_settings_on_update() {
        let dir = std::env::temp_dir().join(format!("keykus-pack-{}", crate::store::new_id()));
        let instance = dir.join("i");
        std::fs::create_dir_all(&instance).unwrap();
        let archive = dir.join("p.mrpack");
        {
            let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            for (n, d) in [("overrides/config/a.toml", "cfg"), ("overrides/options.txt", "pack"), ("client-overrides/config/a.toml", "client"), ("other/x", "no")] {
                zip.start_file(n, o).unwrap();
                zip.write_all(d.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        std::fs::write(instance.join("options.txt"), "mine").unwrap();
        let prefixes = vec!["overrides".to_string(), "client-overrides".to_string()];

        extract_overrides(&archive, &prefixes, &instance, true).unwrap();
        assert_eq!(std::fs::read_to_string(instance.join("options.txt")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(instance.join("config/a.toml")).unwrap(), "client");
        assert!(!instance.join("x").exists());

        extract_overrides(&archive, &prefixes, &instance, false).unwrap();
        assert_eq!(std::fs::read_to_string(instance.join("options.txt")).unwrap(), "pack");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
