//! Resolves a version, fetches everything it needs and starts the game.

use crate::forge;
use crate::net::{stage, Download, Net, Report};
use crate::paths::Paths;
use crate::store::{Account, Loader, Profile, Settings};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

const MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const JAVA_INDEX_URL: &str = "https://piston-meta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
const RESOURCES_URL: &str = "https://resources.download.minecraft.net";
const LIBRARIES_URL: &str = "https://libraries.minecraft.net/";
const OS_VERSION: &str = "10.0";

// ---- Version manifest ------------------------------------------------------

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ManifestEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sha1: String,
    #[serde(default)]
    pub release_time: String,
}

#[derive(Deserialize, Serialize)]
struct Manifest {
    versions: Vec<ManifestEntry>,
}

/// Falls back to the cached copy so the launcher keeps working without internet.
pub async fn manifest(net: &Net, paths: &Paths) -> Result<Vec<ManifestEntry>> {
    let cache = paths.meta().join("version_manifest.json");
    match net.json::<Manifest>(MANIFEST_URL).await {
        Ok(m) => {
            tokio::fs::create_dir_all(paths.meta()).await?;
            tokio::fs::write(&cache, serde_json::to_vec(&m)?).await?;
            Ok(m.versions)
        }
        Err(e) => {
            let bytes = tokio::fs::read(&cache).await.map_err(|_| e)?;
            Ok(serde_json::from_slice::<Manifest>(&bytes)?.versions)
        }
    }
}

// ---- Version JSON ----------------------------------------------------------

#[derive(Clone, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct VersionJson {
    pub id: String,
    pub inherits_from: Option<String>,
    pub main_class: Option<String>,
    pub minecraft_arguments: Option<String>,
    pub arguments: Option<Arguments>,
    pub asset_index: Option<AssetIndexRef>,
    pub downloads: Option<VersionDownloads>,
    pub java_version: Option<JavaVersion>,
    pub libraries: Vec<Library>,
    pub logging: Option<Logging>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
}

#[derive(Clone, Deserialize, Debug, Default)]
#[serde(default)]
pub struct Arguments {
    pub game: Vec<Arg>,
    pub jvm: Vec<Arg>,
}

#[derive(Clone, Deserialize, Debug)]
#[serde(untagged)]
pub enum Arg {
    Plain(String),
    Ruled {
        #[serde(default)]
        rules: Vec<Rule>,
        value: ArgValue,
    },
}

#[derive(Clone, Deserialize, Debug)]
#[serde(untagged)]
pub enum ArgValue {
    One(String),
    Many(Vec<String>),
}

#[derive(Clone, Deserialize, Debug)]
pub struct Rule {
    pub action: String,
    pub os: Option<OsRule>,
    pub features: Option<HashMap<String, bool>>,
}

#[derive(Clone, Deserialize, Debug)]
pub struct OsRule {
    pub name: Option<String>,
    pub arch: Option<String>,
    pub version: Option<String>,
}

#[derive(Clone, Deserialize, Debug)]
pub struct AssetIndexRef {
    pub id: String,
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

#[derive(Clone, Deserialize, Debug)]
pub struct VersionDownloads {
    pub client: Artifact,
    /// Missing for the oldest versions, which had no dedicated server.
    pub server: Option<Artifact>,
}

#[derive(Clone, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersion {
    pub component: String,
}

#[derive(Clone, Deserialize, Debug)]
pub struct Artifact {
    pub path: Option<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    pub url: String,
}

#[derive(Clone, Deserialize, Debug, Default)]
#[serde(default)]
pub struct Library {
    pub name: String,
    pub url: Option<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    pub downloads: Option<LibraryDownloads>,
    pub rules: Option<Vec<Rule>>,
    pub natives: Option<HashMap<String, String>>,
    pub extract: Option<Extract>,
}

#[derive(Clone, Deserialize, Debug, Default)]
#[serde(default)]
pub struct LibraryDownloads {
    pub artifact: Option<Artifact>,
    pub classifiers: Option<HashMap<String, Artifact>>,
}

#[derive(Clone, Deserialize, Debug, Default)]
#[serde(default)]
pub struct Extract {
    pub exclude: Vec<String>,
}

#[derive(Clone, Deserialize, Debug)]
pub struct Logging {
    pub client: Option<LoggingClient>,
}

#[derive(Clone, Deserialize, Debug)]
pub struct LoggingClient {
    pub argument: String,
    pub file: LoggingFile,
}

#[derive(Clone, Deserialize, Debug)]
pub struct LoggingFile {
    pub id: String,
    pub sha1: String,
    pub size: u64,
    pub url: String,
}

// ---- Rules -----------------------------------------------------------------

fn os_matches(os: &OsRule) -> bool {
    if os.name.as_deref().is_some_and(|n| n != "windows") {
        return false;
    }
    if os.arch.as_deref().is_some_and(|a| !matches!(a, "x64" | "x86_64" | "amd64")) {
        return false;
    }
    if let Some(v) = &os.version {
        if !regex::Regex::new(v).is_ok_and(|r| r.is_match(OS_VERSION)) {
            return false;
        }
    }
    true
}

fn rules_allow(rules: &[Rule], features: &HashSet<&str>) -> bool {
    let mut allowed = false;
    for rule in rules {
        let os_ok = rule.os.as_ref().is_none_or(os_matches);
        let features_ok = rule
            .features
            .as_ref()
            .is_none_or(|f| f.iter().all(|(k, want)| features.contains(k.as_str()) == *want));
        if os_ok && features_ok {
            allowed = rule.action == "allow";
        }
    }
    allowed
}

fn flatten_args(args: &[Arg], features: &HashSet<&str>) -> Vec<String> {
    let mut out = Vec::new();
    for arg in args {
        match arg {
            Arg::Plain(s) => out.push(s.clone()),
            Arg::Ruled { rules, value } if rules_allow(rules, features) => match value {
                ArgValue::One(s) => out.push(s.clone()),
                ArgValue::Many(list) => out.extend(list.iter().cloned()),
            },
            Arg::Ruled { .. } => {}
        }
    }
    out
}

// ---- Loading and merging ---------------------------------------------------

fn version_file(paths: &Paths, id: &str) -> PathBuf {
    paths.versions().join(id).join(format!("{id}.json"))
}

async fn read_version(path: &Path) -> Result<VersionJson> {
    let bytes = tokio::fs::read(path).await?;
    serde_json::from_slice(&bytes).with_context(|| format!("{} okunamadı", path.display()))
}

pub(crate) async fn ensure_vanilla(net: &Net, paths: &Paths, id: &str) -> Result<VersionJson> {
    let file = version_file(paths, id);
    if !file.exists() {
        let list = manifest(net, paths).await.context("sürüm listesi alınamadı")?;
        let entry = list
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| anyhow!("{id} sürümü bulunamadı"))?;
        net.fetch(&Download {
            url: entry.url.clone(),
            path: file.clone(),
            sha1: Some(entry.sha1.clone()),
            size: None,
        })
        .await?;
    }
    read_version(&file).await
}

fn merge(child: VersionJson, parent: VersionJson) -> VersionJson {
    let arguments = match (parent.arguments, child.arguments) {
        (Some(mut p), Some(c)) => {
            p.game.extend(c.game);
            p.jvm.extend(c.jvm);
            Some(p)
        }
        (p, c) => p.or(c),
    };
    let mut libraries = child.libraries;
    libraries.extend(parent.libraries);
    VersionJson {
        id: child.id,
        inherits_from: None,
        main_class: child.main_class.or(parent.main_class),
        minecraft_arguments: child.minecraft_arguments.or(parent.minecraft_arguments),
        arguments,
        asset_index: child.asset_index.or(parent.asset_index),
        downloads: child.downloads.or(parent.downloads),
        java_version: child.java_version.or(parent.java_version),
        libraries,
        logging: child.logging.or(parent.logging),
        kind: child.kind.or(parent.kind),
    }
}

// ---- Mod loaders -----------------------------------------------------------

fn loader_meta(loader: Loader) -> Option<&'static str> {
    match loader {
        Loader::Fabric => Some("https://meta.fabricmc.net/v2"),
        Loader::Quilt => Some("https://meta.quiltmc.org/v3"),
        _ => None,
    }
}

fn loader_name(loader: Loader) -> &'static str {
    match loader {
        Loader::Vanilla => "Vanilla",
        Loader::Fabric => "Fabric",
        Loader::Quilt => "Quilt",
        Loader::Forge => "Forge",
        Loader::NeoForge => "NeoForge",
    }
}

/// Newest first by number, a release ahead of its own pre-releases.
/// Quilt's meta lists its loaders in no particular order, so the first entry isn't the newest.
fn newest_first(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |v: &str| {
        let (number, pre) = v.split_once(['-', '+']).unwrap_or((v, ""));
        let parts: Vec<u64> = number.split('.').map(|p| p.parse().unwrap_or(0)).collect();
        let pre_parts: Vec<(u64, String)> = pre
            .split('.')
            .filter(|p| !p.is_empty())
            .map(|p| p.parse::<u64>().map_or((0, p.to_string()), |n| (n, String::new())))
            .collect();
        (parts, pre.is_empty(), pre_parts)
    };
    key(b).cmp(&key(a))
}

fn sorted_versions(list: &[Value]) -> Vec<Value> {
    let mut list = list.to_vec();
    list.sort_by(|a, b| newest_first(a["loader"]["version"].as_str().unwrap_or(""), b["loader"]["version"].as_str().unwrap_or("")));
    list
}

/// Selectable loader versions for a game version, newest first.
pub async fn loader_versions(net: &Net, loader: Loader, game: &str) -> Result<Vec<String>> {
    if matches!(loader, Loader::Forge | Loader::NeoForge) {
        return forge::all_versions(net, loader, game).await;
    }
    let Some(base) = loader_meta(loader) else { return Ok(Vec::new()) };
    let list: Vec<Value> = net.json(&format!("{base}/versions/loader/{game}")).await
        .with_context(|| format!("{} bilgisi alınamadı", loader_name(loader)))?;
    Ok(sorted_versions(&list).iter().filter_map(|v| v["loader"]["version"].as_str().map(str::to_string)).collect())
}

pub async fn latest_loader(net: &Net, loader: Loader, game: &str) -> Result<String> {
    if matches!(loader, Loader::Forge | Loader::NeoForge) {
        return forge::latest(net, loader, game).await;
    }
    let base = loader_meta(loader).ok_or_else(|| anyhow!("vanilla için loader yok"))?;
    let list: Vec<Value> = net.json(&format!("{base}/versions/loader/{game}")).await
        .with_context(|| format!("{} bilgisi alınamadı", loader_name(loader)))?;
    let list = sorted_versions(&list);
    let version = |v: &Value| v["loader"]["version"].as_str().map(str::to_string);
    let stable = list.iter().find(|v| match loader {
        Loader::Fabric => v["loader"]["stable"].as_bool().unwrap_or(false),
        _ => version(v).is_some_and(|s| !s.contains('-')),
    });
    stable
        .or(list.first())
        .and_then(version)
        .ok_or_else(|| anyhow!("{}, {game} sürümünü desteklemiyor", loader_name(loader)))
}

async fn ensure_loader(net: &Net, paths: &Paths, profile: &Profile) -> Result<String> {
    let base = loader_meta(profile.loader).ok_or_else(|| anyhow!("vanilla için loader yok"))?;
    let loader_version = match &profile.loader_version {
        Some(v) => v.clone(),
        None => latest_loader(net, profile.loader, &profile.version).await?,
    };
    let prefix = match profile.loader {
        Loader::Quilt => "quilt-loader",
        _ => "fabric-loader",
    };
    let id = format!("{prefix}-{loader_version}-{}", profile.version);
    let file = version_file(paths, &id);
    if !file.exists() {
        let url = format!(
            "{base}/versions/loader/{}/{loader_version}/profile/json",
            profile.version
        );
        let json: Value = net.json(&url).await.context("loader profili alınamadı")?;
        tokio::fs::create_dir_all(file.parent().unwrap()).await?;
        tokio::fs::write(&file, serde_json::to_vec(&json)?).await?;
    }
    Ok(id)
}

// ---- Libraries -------------------------------------------------------------

pub(crate) fn maven_path(coord: &str) -> Option<String> {
    let (coord, ext) = coord.split_once('@').unwrap_or((coord, "jar"));
    let parts: Vec<&str> = coord.split(':').collect();
    let (group, artifact, version) = (parts.first()?, parts.get(1)?, parts.get(2)?);
    let classifier = parts.get(3).map(|c| format!("-{c}")).unwrap_or_default();
    Some(format!(
        "{}/{artifact}/{version}/{artifact}-{version}{classifier}.{ext}",
        group.replace('.', "/")
    ))
}

/// Identity without the version, so a loader's library replaces the vanilla one.
fn library_key(coord: &str) -> String {
    let parts: Vec<&str> = coord.split(':').collect();
    format!(
        "{}:{}:{}",
        parts.first().unwrap_or(&""),
        parts.get(1).unwrap_or(&""),
        parts.get(3).unwrap_or(&"")
    )
}

struct NativeJar {
    path: PathBuf,
    exclude: Vec<String>,
}

fn collect_libraries(
    v: &VersionJson,
    paths: &Paths,
    items: &mut Vec<Download>,
) -> Result<(Vec<PathBuf>, Vec<NativeJar>)> {
    let features = HashSet::new();
    let root = paths.libraries();
    let mut seen = HashSet::new();
    let mut classpath = Vec::new();
    let mut natives = Vec::new();

    for lib in &v.libraries {
        if lib.rules.as_ref().is_some_and(|r| !rules_allow(r, &features)) {
            continue;
        }
        // 1.14-1.18 list some libraries twice: plain, then again carrying the natives.
        if !seen.insert((library_key(&lib.name), lib.natives.is_some())) {
            continue;
        }

        let downloads = lib.downloads.clone().unwrap_or_default();
        if let Some(a) = downloads.artifact {
            let rel = a.path.clone().or_else(|| maven_path(&lib.name))
                .ok_or_else(|| anyhow!("geçersiz kütüphane: {}", lib.name))?;
            let path = root.join(rel);
            if !a.url.is_empty() {
                items.push(Download { url: a.url, path: path.clone(), sha1: a.sha1, size: a.size });
            }
            classpath.push(path);
        } else if lib.natives.is_none() {
            // Maven-style entry, as used by loader profiles.
            let rel = maven_path(&lib.name).ok_or_else(|| anyhow!("geçersiz kütüphane: {}", lib.name))?;
            let base = lib.url.as_deref().unwrap_or(LIBRARIES_URL);
            let path = root.join(&rel);
            items.push(Download {
                url: format!("{}/{rel}", base.trim_end_matches('/')),
                path: path.clone(),
                sha1: lib.sha1.clone(),
                size: lib.size,
            });
            classpath.push(path);
        }

        if let Some(classifier) = lib.natives.as_ref().and_then(|n| n.get("windows")) {
            let classifier = classifier.replace("${arch}", "64");
            if let Some(a) = downloads.classifiers.and_then(|mut c| c.remove(&classifier)) {
                let rel = a.path.clone()
                    .or_else(|| maven_path(&format!("{}:{classifier}", lib.name)))
                    .ok_or_else(|| anyhow!("geçersiz kütüphane: {}", lib.name))?;
                let path = root.join(rel);
                items.push(Download { url: a.url, path: path.clone(), sha1: a.sha1, size: a.size });
                natives.push(NativeJar {
                    path,
                    exclude: lib.extract.clone().unwrap_or_default().exclude,
                });
            }
        }
    }
    let mut unique = HashSet::new();
    classpath.retain(|p| unique.insert(p.clone()));
    Ok((classpath, natives))
}

fn extract_natives(jars: &[NativeJar], dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    for jar in jars {
        let file = std::fs::File::open(&jar.path)?;
        let mut zip = zip::ZipArchive::new(file)?;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let Some(rel) = entry.enclosed_name() else { continue };
            let name = rel.to_string_lossy().replace('\\', "/");
            let skip = name.starts_with("META-INF/")
                || jar.exclude.iter().any(|e| name.starts_with(e.as_str()));
            if skip || entry.is_dir() {
                continue;
            }
            let out = dir.join(&rel);
            // A running instance keeps its DLLs locked; matching size means nothing to do.
            if std::fs::metadata(&out).is_ok_and(|m| m.len() == entry.size()) {
                continue;
            }
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut writer = std::fs::File::create(&out)?;
            std::io::copy(&mut entry, &mut writer)?;
        }
    }
    Ok(())
}

// ---- Assets ----------------------------------------------------------------

#[derive(Deserialize)]
struct AssetIndex {
    objects: HashMap<String, AssetObject>,
    #[serde(rename = "virtual", default)]
    is_virtual: bool,
    #[serde(default)]
    map_to_resources: bool,
}

#[derive(Deserialize)]
struct AssetObject {
    hash: String,
    size: u64,
}

fn object_path(root: &Path, hash: &str) -> PathBuf {
    root.join("objects").join(&hash[..2]).join(hash)
}

/// Old versions read assets from a plain folder instead of the object store.
fn copy_legacy_assets(index: &AssetIndex, root: &Path, target: &Path) -> Result<()> {
    for (name, obj) in &index.objects {
        let out = target.join(name);
        if out.exists() {
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(object_path(root, &obj.hash), &out)?;
    }
    Ok(())
}

// ---- Java ------------------------------------------------------------------

pub(crate) async fn plan_java(
    net: &Net,
    paths: &Paths,
    component: &str,
    items: &mut Vec<Download>,
) -> Result<PathBuf> {
    let dir = paths.java().join(component);
    let cache = paths.java().join(format!("{component}.json"));
    let manifest: Value = if cache.exists() {
        serde_json::from_slice(&tokio::fs::read(&cache).await?)?
    } else {
        let index: Value = net.json(JAVA_INDEX_URL).await.context("Java listesi alınamadı")?;
        let url = index["windows-x64"][component][0]["manifest"]["url"]
            .as_str()
            .ok_or_else(|| anyhow!("{component} için Java bulunamadı"))?;
        let manifest: Value = net.json(url).await?;
        tokio::fs::create_dir_all(paths.java()).await?;
        tokio::fs::write(&cache, serde_json::to_vec(&manifest)?).await?;
        manifest
    };

    let files = manifest["files"].as_object().ok_or_else(|| anyhow!("Java manifesti bozuk"))?;
    for (rel, info) in files {
        if info["type"] != "file" {
            continue;
        }
        let raw = &info["downloads"]["raw"];
        items.push(Download {
            url: raw["url"].as_str().unwrap_or_default().to_string(),
            path: dir.join(rel),
            sha1: raw["sha1"].as_str().map(str::to_string),
            size: raw["size"].as_u64(),
        });
    }
    Ok(dir.join("bin").join("java.exe"))
}

/// Mojang's Java for a version, downloaded on first use; servers need the same one the game does.
pub async fn runtime_for(net: &Net, paths: &Paths, version: &str, report: &Report) -> Result<PathBuf> {
    // Two servers installing together would otherwise fetch the same few thousand files twice.
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = ONE_AT_A_TIME.lock().await;
    let json = ensure_vanilla(net, paths, version).await?;
    let component = json.java_version.as_ref().map(|j| j.component.as_str()).unwrap_or("jre-legacy");
    let mut items = Vec::new();
    let java = plan_java(net, paths, component, &mut items).await?;
    net.download_all(items, report, false).await?;
    Ok(java)
}

/// `javaw.exe` reports startup errors in a message box and then sits waiting for a click,
/// which would hide them from us. `java.exe` writes them to the stream the launcher reads.
pub(crate) fn console_java(path: &Path) -> PathBuf {
    let is_gui = path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("javaw.exe"));
    let sibling = path.with_file_name("java.exe");
    if is_gui && sibling.exists() { sibling } else { path.to_path_buf() }
}

// ---- Prepare ---------------------------------------------------------------

/// Forge's boot layer ignores a jar named `<version id>.jar`; under any other name
/// the vanilla client would be loaded as a second copy of the game.
fn game_jar_for(paths: &Paths, id: &str, client_jar: &Path) -> Result<PathBuf> {
    let target = paths.versions().join(id).join(format!("{id}.jar"));
    let expected = std::fs::metadata(client_jar)?.len();
    if !std::fs::metadata(&target).is_ok_and(|m| m.len() == expected) {
        let _ = std::fs::remove_file(&target);
        // A hard link costs no space; FAT-formatted USB sticks can't do it, so copy there.
        if std::fs::hard_link(client_jar, &target).is_err() {
            std::fs::copy(client_jar, &target)?;
        }
    }
    Ok(target)
}

pub struct Prepared {
    version: VersionJson,
    java: PathBuf,
    classpath: Vec<PathBuf>,
    natives_dir: PathBuf,
    assets_root: PathBuf,
    game_assets: PathBuf,
    asset_id: String,
    log_config: Option<(String, PathBuf)>,
    game_dir: PathBuf,
    libraries_dir: PathBuf,
}

/// `strict` re-verifies every file by hash and redoes loader patching.
pub async fn prepare(
    net: &Net,
    paths: &Paths,
    profile: &Profile,
    settings: &Settings,
    report: &Report,
    strict: bool,
) -> Result<Prepared> {
    stage(report, "Sürüm hazırlanıyor");
    let vanilla = ensure_vanilla(net, paths, &profile.version).await?;
    let mut patcher = None;
    let version = match profile.loader {
        Loader::Vanilla => vanilla,
        Loader::Fabric | Loader::Quilt => {
            let id = ensure_loader(net, paths, profile).await?;
            merge(read_version(&version_file(paths, &id)).await?, vanilla)
        }
        Loader::Forge | Loader::NeoForge => {
            let install = forge::begin(net, paths, profile, strict).await?;
            let merged = merge(read_version(&version_file(paths, &install.id)).await?, vanilla);
            patcher = Some(install);
            merged
        }
    };

    let mut items = Vec::new();
    if let Some(install) = &patcher {
        install.queue_libraries(paths, &mut items)?;
    }

    let client = version.downloads.as_ref().ok_or_else(|| anyhow!("istemci bilgisi yok"))?;
    let client_jar = paths.versions().join(&profile.version).join(format!("{}.jar", profile.version));
    items.push(Download {
        url: client.client.url.clone(),
        path: client_jar.clone(),
        sha1: client.client.sha1.clone(),
        size: client.client.size,
    });

    let (mut classpath, native_jars) = collect_libraries(&version, paths, &mut items)?;

    let asset_ref = version.asset_index.as_ref().ok_or_else(|| anyhow!("asset bilgisi yok"))?;
    let assets_root = paths.assets();
    let index_path = assets_root.join("indexes").join(format!("{}.json", asset_ref.id));
    net.fetch(&Download {
        url: asset_ref.url.clone(),
        path: index_path.clone(),
        sha1: Some(asset_ref.sha1.clone()),
        size: Some(asset_ref.size),
    })
    .await?;
    let index: AssetIndex = serde_json::from_slice(&tokio::fs::read(&index_path).await?)?;
    for obj in index.objects.values() {
        items.push(Download {
            url: format!("{RESOURCES_URL}/{}/{}", &obj.hash[..2], obj.hash),
            path: object_path(&assets_root, &obj.hash),
            sha1: Some(obj.hash.clone()),
            size: Some(obj.size),
        });
    }

    let log_config = match version.logging.as_ref().and_then(|l| l.client.as_ref()) {
        Some(c) => {
            let path = assets_root.join("log_configs").join(&c.file.id);
            items.push(Download {
                url: c.file.url.clone(),
                path: path.clone(),
                sha1: Some(c.file.sha1.clone()),
                size: Some(c.file.size),
            });
            Some((c.argument.clone(), path))
        }
        None => None,
    };

    let java_override = [profile.java_path.trim(), settings.java_path.trim()]
        .into_iter()
        .find(|p| !p.is_empty());
    let java = match java_override {
        Some(path) => console_java(Path::new(path)),
        None => {
            let component = version.java_version.as_ref()
                .map(|j| j.component.as_str())
                .unwrap_or("jre-legacy");
            plan_java(net, paths, component, &mut items).await?
        }
    };

    net.download_all(items, report, strict).await?;

    if let Some(install) = &patcher {
        install.finish(paths, &java, &client_jar, &profile.version, profile.loader, report).await?;
        classpath.push(game_jar_for(paths, &install.id, &client_jar)?);
    } else {
        classpath.push(client_jar);
    }

    stage(report, "Oyun başlatılıyor");
    let natives_dir = paths.natives(&version.id);
    if strict {
        // Best effort: another running profile may hold these DLLs open.
        let _ = tokio::fs::remove_dir_all(&natives_dir).await;
    }
    let dir = natives_dir.clone();
    tokio::task::spawn_blocking(move || extract_natives(&native_jars, &dir)).await??;

    let game_dir = paths.instance(&profile.id);
    tokio::fs::create_dir_all(&game_dir).await?;
    write_default_options(&game_dir, &settings.game_language);

    let game_assets = if index.map_to_resources {
        game_dir.join("resources")
    } else if index.is_virtual {
        assets_root.join("virtual").join(&asset_ref.id)
    } else {
        assets_root.clone()
    };
    if index.map_to_resources || index.is_virtual {
        let (root, target) = (assets_root.clone(), game_assets.clone());
        tokio::task::spawn_blocking(move || copy_legacy_assets(&index, &root, &target)).await??;
    }

    Ok(Prepared {
        asset_id: asset_ref.id.clone(),
        version,
        java,
        classpath,
        natives_dir,
        assets_root,
        game_assets,
        log_config,
        game_dir,
        libraries_dir: paths.libraries(),
    })
}

/// First run of a profile: pick the language and skip the accessibility prompt.
/// Never touches an options file the player already has.
fn write_default_options(game_dir: &Path, language: &str) {
    let file = game_dir.join("options.txt");
    if file.exists() || language.is_empty() {
        return;
    }
    let _ = std::fs::write(file, format!("lang:{language}\nonboardAccessibility:false\n"));
}

// ---- Launch ----------------------------------------------------------------

pub struct Command {
    pub java: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub wrapper: Vec<String>,
    pub env: Vec<(String, String)>,
    pub priority: u32,
}

/// Splits on spaces, keeping double-quoted parts together.
pub fn split_command(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let (mut quoted, mut started) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    parts.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        parts.push(current);
    }
    parts
}

pub fn parse_env(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .filter(|(key, _)| !key.trim().is_empty())
        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        .collect()
}

/// Windows priority class for the game process; 0 leaves it at normal.
fn priority_flag(name: &str) -> u32 {
    match name {
        "above" => 0x0000_8000,
        "high" => 0x0000_0080,
        _ => 0,
    }
}

/// What hook commands can read; the names match Prism Launcher's, so existing scripts work.
pub fn hook_env(profile: &Profile, cmd: &Command) -> Vec<(String, String)> {
    let mut env = vec![
        ("INST_NAME".to_string(), profile.name.clone()),
        ("INST_ID".to_string(), profile.id.clone()),
        ("INST_DIR".to_string(), path_str(&cmd.cwd)),
        ("INST_MC_DIR".to_string(), path_str(&cmd.cwd)),
        ("INST_JAVA".to_string(), path_str(&cmd.java)),
    ];
    env.extend(cmd.env.iter().cloned());
    env
}

#[derive(Clone, serde::Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub enum QuickPlay {
    World(String),
    Server(String),
    /// The game's own trial: a fixed world that ends after five in-game days.
    Demo,
}

#[derive(Default)]
pub struct LaunchExtras {
    pub quick: Option<QuickPlay>,
    /// JVM arguments for the skin agent; when present the session uses the agent's auth type.
    pub agent_args: Vec<String>,
    /// Set when playing on a signed-in account.
    pub session: Option<SessionAuth>,
}

pub struct SessionAuth {
    pub token: String,
    pub user_type: &'static str,
    pub xuid: String,
}

/// G1 tuned for short pauses on a desktop client; on by default, off in settings.
pub(crate) const PERFORMANCE_FLAGS: [&str; 11] = [
    "-XX:+UseG1GC",
    "-XX:+ParallelRefProcEnabled",
    "-XX:MaxGCPauseMillis=100",
    "-XX:+UnlockExperimentalVMOptions",
    "-XX:+DisableExplicitGC",
    "-XX:G1NewSizePercent=20",
    "-XX:G1MaxNewSizePercent=40",
    "-XX:G1HeapRegionSize=16M",
    "-XX:G1ReservePercent=20",
    "-XX:InitiatingHeapOccupancyPercent=15",
    "-XX:+PerfDisableSharedMem",
];

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn substitute(arg: &str, vars: &HashMap<&str, String>) -> String {
    let mut out = arg.to_string();
    for (key, value) in vars {
        let token = format!("${{{key}}}");
        if out.contains(&token) {
            out = out.replace(&token, value);
        }
    }
    out
}

pub fn build_command(
    p: &Prepared,
    profile: &Profile,
    account: &Account,
    settings: &Settings,
    extras: &LaunchExtras,
) -> Result<Command> {
    let memory = if profile.memory_mb > 0 { profile.memory_mb } else { settings.memory_mb }.max(512);
    let (width, height) = if profile.width > 0 && profile.height > 0 {
        (profile.width, profile.height)
    } else {
        (settings.width, settings.height)
    };
    let custom_size = width > 0 && height > 0;
    let mut features = HashSet::new();
    if custom_size {
        features.insert("has_custom_resolution");
    }
    match &extras.quick {
        Some(QuickPlay::World(_)) => {
            features.insert("is_quick_play_singleplayer");
        }
        Some(QuickPlay::Server(_)) => {
            features.insert("is_quick_play_multiplayer");
        }
        Some(QuickPlay::Demo) => {
            features.insert("is_demo_user");
        }
        None => {}
    }
    let (quick_world, quick_server) = match &extras.quick {
        Some(QuickPlay::World(w)) => (w.clone(), String::new()),
        Some(QuickPlay::Server(s)) => (String::new(), s.clone()),
        Some(QuickPlay::Demo) | None => (String::new(), String::new()),
    };
    // Offline sessions use a dummy token; the skin agent expects a Yggdrasil-style session.
    let (access_token, user_type, xuid) = match &extras.session {
        Some(s) => (s.token.clone(), s.user_type, s.xuid.clone()),
        None if !extras.agent_args.is_empty() => (account.uuid.clone(), "mojang", String::new()),
        None => ("0".to_string(), "legacy", String::new()),
    };

    let classpath = p.classpath.iter().map(|c| path_str(c)).collect::<Vec<_>>().join(";");
    let vars: HashMap<&str, String> = HashMap::from([
        ("auth_player_name", account.name.clone()),
        ("version_name", p.version.id.clone()),
        ("game_directory", path_str(&p.game_dir)),
        ("assets_root", path_str(&p.assets_root)),
        ("game_assets", path_str(&p.game_assets)),
        ("assets_index_name", p.asset_id.clone()),
        ("auth_uuid", account.uuid.clone()),
        ("auth_access_token", access_token.clone()),
        ("auth_session", access_token),
        ("clientid", String::new()),
        ("auth_xuid", xuid),
        ("user_type", user_type.to_string()),
        ("quickPlaySingleplayer", quick_world),
        ("quickPlayMultiplayer", quick_server),
        ("user_properties", "{}".to_string()),
        ("version_type", p.version.kind.clone().unwrap_or_else(|| "release".into())),
        ("natives_directory", path_str(&p.natives_dir)),
        ("launcher_name", "Keykus Launcher".to_string()),
        ("launcher_version", env!("CARGO_PKG_VERSION").to_string()),
        ("classpath", classpath),
        ("classpath_separator", ";".to_string()),
        ("library_directory", path_str(&p.libraries_dir)),
        ("resolution_width", width.to_string()),
        ("resolution_height", height.to_string()),
    ]);

    let (jvm, mut game) = match &p.version.arguments {
        Some(a) if !a.jvm.is_empty() => (flatten_args(&a.jvm, &features), flatten_args(&a.game, &features)),
        other => {
            let jvm = vec![
                "-Djava.library.path=${natives_directory}".to_string(),
                "-cp".to_string(),
                "${classpath}".to_string(),
            ];
            let game = other.as_ref().map(|a| flatten_args(&a.game, &features)).unwrap_or_default();
            (jvm, game)
        }
    };
    if let Some(legacy) = &p.version.minecraft_arguments {
        game.extend(legacy.split_whitespace().map(str::to_string));
        if custom_size {
            game.extend(["--width".into(), width.to_string(), "--height".into(), height.to_string()]);
        }
    }
    if profile.fullscreen {
        game.push("--fullscreen".to_string());
    }
    // Older versions have no argument rules, so the flag is added by hand.
    if matches!(extras.quick, Some(QuickPlay::Demo)) && !game.iter().any(|a| a == "--demo") {
        game.push("--demo".to_string());
    }
    // Before Quick Play existed, servers were joined with these two flags.
    if let Some(QuickPlay::Server(address)) = &extras.quick {
        if !game.iter().any(|a| a == "--quickPlayMultiplayer") {
            let (host, port) = address.rsplit_once(':').unwrap_or((address.as_str(), "25565"));
            game.extend(["--server".to_string(), host.to_string(), "--port".to_string(), port.to_string()]);
        }
    }

    let mut args = vec![
        format!("-Xmx{memory}M"),
        format!("-Xms{}M", memory.min(1024)),
        "-Dstdout.encoding=UTF-8".to_string(),
        "-Dstderr.encoding=UTF-8".to_string(),
    ];
    args.extend(jvm.iter().map(|a| substitute(a, &vars)));
    if let Some((argument, path)) = &p.log_config {
        args.push(argument.replace("${path}", &path_str(path)));
    }
    if settings.performance_jvm {
        args.extend(PERFORMANCE_FLAGS.iter().map(|f| f.to_string()));
    }
    args.extend(extras.agent_args.iter().cloned());
    // Later flags win in the JVM, so the player's own choices go last.
    args.extend(settings.jvm_args.split_whitespace().map(str::to_string));
    args.extend(profile.jvm_args.split_whitespace().map(str::to_string));
    args.push(p.version.main_class.clone().ok_or_else(|| anyhow!("mainClass yok"))?);
    args.extend(game.iter().map(|a| substitute(a, &vars)));

    Ok(Command {
        java: p.java.clone(),
        args,
        cwd: p.game_dir.clone(),
        wrapper: split_command(&profile.wrapper),
        env: parse_env(&profile.env_vars),
        priority: priority_flag(&settings.priority),
    })
}

/// Vanilla's log4j config prints XML events; only the message is worth showing.
fn clean_line(raw: &str) -> Option<String> {
    let t = raw.trim_end();
    let s = t.trim_start();
    if let Some(i) = s.find("<![CDATA[") {
        let rest = &s[i + 9..];
        return Some(rest.split("]]>").next().unwrap_or(rest).to_string());
    }
    if s.is_empty() || s.starts_with("<log4j:") || s.starts_with("</log4j:") {
        return None;
    }
    Some(t.to_string())
}

pub(crate) async fn pump<R, F>(stream: R, on_line: F)
where
    R: AsyncRead + Unpin,
    F: Fn(String),
{
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if let Some(line) = clean_line(&String::from_utf8_lossy(&buf)) {
                    on_line(line);
                }
            }
        }
    }
}

/// Runs until the game exits; dropping the future kills the process.
pub async fn run<F>(cmd: Command, on_line: F) -> Result<i32>
where
    F: Fn(String) + Clone + Send + Sync + 'static,
{
    if !cmd.java.exists() {
        bail!("Java bulunamadı: {}", cmd.java.display());
    }
    let mut process = match cmd.wrapper.split_first() {
        Some((program, rest)) => {
            let mut wrapped = tokio::process::Command::new(program);
            wrapped.args(rest).arg(&cmd.java);
            wrapped
        }
        None => tokio::process::Command::new(&cmd.java),
    };
    let mut child = process
        .args(&cmd.args)
        .envs(cmd.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&cmd.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000 | cmd.priority)
        .kill_on_drop(true)
        .spawn()
        .context("oyun başlatılamadı")?;

    let stdout = child.stdout.take().ok_or_else(|| anyhow!("stdout yok"))?;
    let stderr = child.stderr.take().ok_or_else(|| anyhow!("stderr yok"))?;
    let (a, b) = (on_line.clone(), on_line);
    tokio::spawn(async move { pump(stdout, a).await });
    tokio::spawn(async move { pump(stderr, b).await });

    let status = child.wait().await?;
    Ok(status.code().unwrap_or(-1))
}

/// Runs one of the player's own commands through cmd.exe and returns its exit code.
pub async fn run_hook<F>(line: &str, env: &[(String, String)], cwd: &Path, on_line: F) -> Result<i32>
where
    F: Fn(String) + Clone + Send + Sync + 'static,
{
    let mut child = tokio::process::Command::new("cmd")
        // /S takes the outer quotes off and keeps everything inside exactly as typed.
        .raw_arg(format!("/S /C \"{}\"", line.trim()))
        .envs(env.iter().map(|(k, v)| (k, v)))
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x0800_0000)
        .kill_on_drop(true)
        .spawn()
        .context("komut başlatılamadı")?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("stdout yok"))?;
    let stderr = child.stderr.take().ok_or_else(|| anyhow!("stderr yok"))?;
    let (a, b) = (on_line.clone(), on_line);
    tokio::spawn(async move { pump(stdout, a).await });
    tokio::spawn(async move { pump(stderr, b).await });
    Ok(child.wait().await?.code().unwrap_or(-1))
}

#[cfg(test)]
mod loader_order_tests {
    use super::*;

    #[test]
    fn loader_versions_sort_newest_first() {
        let mut list = vec!["0.20.0-beta.9", "0.24.0", "0.29.1", "0.20.0-beta.10", "0.29.1-beta.2", "0.9.0", "0.29.0"];
        list.sort_by(|a, b| newest_first(a, b));
        assert_eq!(list, ["0.29.1", "0.29.1-beta.2", "0.29.0", "0.24.0", "0.20.0-beta.10", "0.20.0-beta.9", "0.9.0"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hooks_see_their_environment_and_report_the_exit_code() {
        let dir = std::env::temp_dir().join(format!("keykus-hook-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let env = vec![("INST_NAME".to_string(), "Kale".to_string())];
        let code = run_hook(r#"echo %INST_NAME%> "çıktı dosyası.txt""#, &env, &dir, |_| {}).await.unwrap();
        assert_eq!(code, 0);
        assert_eq!(std::fs::read_to_string(dir.join("çıktı dosyası.txt")).unwrap().trim(), "Kale");
        assert_eq!(run_hook("exit 3", &env, &dir, |_| {}).await.unwrap(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_demo_feature_matches_mojangs_argument_rule() {
        // Copied from a release version file.
        let args: Vec<Arg> = serde_json::from_str(r#"["--username", {"rules":[{"action":"allow","features":{"is_demo_user":true}}],"value":"--demo"}]"#).unwrap();
        assert_eq!(flatten_args(&args, &HashSet::from(["is_demo_user"])), vec!["--username", "--demo"]);
        assert_eq!(flatten_args(&args, &HashSet::new()), vec!["--username"]);
        let quick: QuickPlay = serde_json::from_str(r#""demo""#).unwrap();
        assert!(matches!(quick, QuickPlay::Demo));
    }

    #[test]
    fn commands_split_on_spaces_outside_quotes() {
        assert_eq!(split_command(r#""C:\Program Files\x.exe" --a  b"#), vec![r"C:\Program Files\x.exe", "--a", "b"]);
        assert!(split_command("   ").is_empty());
    }

    #[test]
    fn env_lines_are_parsed_and_comments_skipped() {
        let env = parse_env("A=1\n# not this\n\n B = x=y \nbroken");
        assert_eq!(env, vec![("A".to_string(), "1".to_string()), ("B".to_string(), "x=y".to_string())]);
    }

    #[test]
    fn unknown_priority_stays_normal() {
        assert_eq!(priority_flag("normal"), 0);
        assert_eq!(priority_flag("nonsense"), 0);
        assert_eq!(priority_flag("high"), 0x80);
    }

    #[test]
    fn gui_java_is_swapped_for_the_console_one_when_present() {
        let dir = std::env::temp_dir().join(format!("keykus-java-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (gui, console) = (dir.join("javaw.exe"), dir.join("java.exe"));
        std::fs::write(&gui, b"").unwrap();
        assert_eq!(console_java(&gui), gui);
        std::fs::write(&console, b"").unwrap();
        assert_eq!(console_java(&gui), console);
        assert_eq!(console_java(Path::new("C:/x/custom.exe")), Path::new("C:/x/custom.exe"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn maven_paths() {
        assert_eq!(maven_path("a.b:c:1.0").unwrap(), "a/b/c/1.0/c-1.0.jar");
        assert_eq!(
            maven_path("org.lwjgl:lwjgl:3.3.1:natives-windows").unwrap(),
            "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows.jar"
        );
    }

    #[test]
    fn library_key_ignores_version_keeps_classifier() {
        assert_eq!(library_key("a:b:1"), library_key("a:b:2"));
        assert_ne!(library_key("a:b:1"), library_key("a:b:1:natives-windows"));
    }

    #[test]
    fn native_twin_of_a_library_is_kept() {
        let v: VersionJson = serde_json::from_value(serde_json::json!({ "libraries": [
            { "name": "org.lwjgl:lwjgl:3.2.2",
              "downloads": { "artifact": { "path": "a.jar", "url": "u" } } },
            { "name": "org.lwjgl:lwjgl:3.2.2", "natives": { "windows": "natives-windows" },
              "downloads": { "artifact": { "path": "a.jar", "url": "u" },
                             "classifiers": { "natives-windows": { "path": "n.jar", "url": "v" } } } }
        ]}))
        .unwrap();
        let paths = Paths { root: "R".into() };
        let (classpath, natives) = collect_libraries(&v, &paths, &mut Vec::new()).unwrap();
        assert_eq!(classpath.len(), 1);
        assert_eq!(natives.len(), 1);
    }

    #[test]
    fn rules_follow_last_match() {
        let f = HashSet::new();
        let rule = |action: &str, name: Option<&str>| Rule {
            action: action.into(),
            os: name.map(|n| OsRule { name: Some(n.into()), arch: None, version: None }),
            features: None,
        };
        assert!(rules_allow(&[rule("allow", None), rule("disallow", Some("osx"))], &f));
        assert!(!rules_allow(&[rule("allow", None), rule("disallow", Some("windows"))], &f));
        assert!(!rules_allow(&[rule("allow", Some("linux"))], &f));
    }

    #[test]
    fn log4j_xml_is_reduced_to_message() {
        assert_eq!(clean_line("<log4j:Event logger=\"x\">"), None);
        assert_eq!(
            clean_line("  <log4j:Message><![CDATA[Setting user: Keykus]]></log4j:Message>").unwrap(),
            "Setting user: Keykus"
        );
        assert_eq!(clean_line("plain line\r\n").unwrap(), "plain line");
    }
}
