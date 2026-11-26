//! Forge and NeoForge: these ship an installer that must patch the game on first use.

use crate::game::{maven_path, Library};
use crate::net::{stage, Download, Net, Report};
use crate::paths::Paths;
use crate::store::{Loader, Profile};
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;

const FORGE_PROMOS: &str = "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json";
const FORGE_MAVEN: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge";
const NEO_MAVEN: &str = "https://maven.neoforged.net/releases/net/neoforged";
const NEO_VERSIONS: &str = "https://maven.neoforged.net/api/maven/versions/releases/net/neoforged";
/// NeoForge's only release for this game version lives under the old `forge` artifact.
const NEO_LEGACY_GAME: &str = "1.20.1";
const INSTALLED_MARKER: &str = ".installed";

fn display(loader: Loader) -> &'static str {
    if loader == Loader::Forge { "Forge" } else { "NeoForge" }
}

// ---- Choosing a version ----------------------------------------------------

/// `1.21.1` -> `21.1.`, `1.21` -> `21.0.`, `26.1.2` -> `26.1.2.`, `26.3` -> `26.3.0.`
fn neo_prefix(game: &str) -> Option<String> {
    let parts: Vec<&str> = game.split('.').collect();
    if !parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    if parts.first() == Some(&"1") {
        Some(format!("{}.{}.", parts.get(1)?, parts.get(2).unwrap_or(&"0")))
    } else {
        Some(format!("{}.{}.{}.", parts.first()?, parts.get(1)?, parts.get(2).unwrap_or(&"0")))
    }
}

fn pick_newest_stable(versions: Vec<String>) -> Option<String> {
    let stable = versions.iter().rev().find(|v| !v.contains('-')).cloned();
    stable.or_else(|| versions.last().cloned())
}

/// Every installable version for this game version, newest first.
pub async fn all_versions(net: &Net, loader: Loader, game: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Versions {
        versions: Vec<String>,
    }
    if loader == Loader::Forge {
        let meta: HashMap<String, Vec<String>> = net
            .json("https://files.minecraftforge.net/net/minecraftforge/forge/maven-metadata.json")
            .await
            .context("Forge bilgisi alınamadı")?;
        let prefix = format!("{game}-");
        let mut list: Vec<String> = meta
            .get(game)
            .into_iter()
            .flatten()
            // Coordinates are `<game>-<forge>` or `<game>-<forge>-<game>`; the profile keeps only `<forge>`.
            .filter_map(|c| c.strip_prefix(&prefix))
            .map(|v| v.split('-').next().unwrap_or(v).to_string())
            .collect();
        list.reverse();
        return Ok(list);
    }
    if game == NEO_LEGACY_GAME {
        let res: Versions = net.json(&format!("{NEO_VERSIONS}/forge")).await.context("NeoForge bilgisi alınamadı")?;
        let wanted = format!("{game}-");
        return Ok(res.versions.into_iter().rev().filter(|v| v.starts_with(&wanted)).collect());
    }
    let Some(prefix) = neo_prefix(game) else { return Ok(Vec::new()) };
    let res: Versions = net.json(&format!("{NEO_VERSIONS}/neoforge")).await.context("NeoForge bilgisi alınamadı")?;
    Ok(res.versions.into_iter().rev().filter(|v| v.starts_with(&prefix)).collect())
}

pub async fn latest(net: &Net, loader: Loader, game: &str) -> Result<String> {
    let unsupported = || anyhow!("{}, {game} sürümünü desteklemiyor", display(loader));
    if loader == Loader::Forge {
        let res: Value = net.json(FORGE_PROMOS).await.context("Forge bilgisi alınamadı")?;
        let promos = &res["promos"];
        return promos[format!("{game}-recommended")]
            .as_str()
            .or(promos[format!("{game}-latest")].as_str())
            .map(str::to_string)
            .ok_or_else(unsupported);
    }

    #[derive(Deserialize)]
    struct Versions {
        versions: Vec<String>,
    }
    if game == NEO_LEGACY_GAME {
        let res: Versions = net.json(&format!("{NEO_VERSIONS}/forge")).await.context("NeoForge bilgisi alınamadı")?;
        let wanted = format!("{game}-");
        let list = res.versions.into_iter().filter(|v| v.starts_with(&wanted)).collect();
        return pick_newest_stable(list).ok_or_else(unsupported);
    }
    let prefix = neo_prefix(game).ok_or_else(unsupported)?;
    let res: Versions = net.json(&format!("{NEO_VERSIONS}/neoforge")).await.context("NeoForge bilgisi alınamadı")?;
    let list = res.versions.into_iter().filter(|v| v.starts_with(&prefix)).collect();
    pick_newest_stable(list).ok_or_else(unsupported)
}

pub(crate) fn installer_urls(loader: Loader, game: &str, version: &str) -> Vec<String> {
    let url = |base: &str, name: &str, coord: &str| format!("{base}/{coord}/{name}-{coord}-installer.jar");
    match loader {
        Loader::NeoForge if version.starts_with(&format!("{NEO_LEGACY_GAME}-")) => {
            vec![url(&format!("{NEO_MAVEN}/forge"), "forge", version)]
        }
        Loader::NeoForge => vec![url(&format!("{NEO_MAVEN}/neoforge"), "neoforge", version)],
        // Forge's coordinates grew a trailing game version for a stretch of old releases.
        _ => vec![
            url(FORGE_MAVEN, "forge", &format!("{game}-{version}")),
            url(FORGE_MAVEN, "forge", &format!("{game}-{version}-{game}")),
            url(FORGE_MAVEN, "forge", &format!("{game}-{version}-{game}.0")),
        ],
    }
}

// ---- Installer -------------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct InstallProfile {
    data: HashMap<String, DataEntry>,
    processors: Vec<Processor>,
    libraries: Vec<Library>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct DataEntry {
    client: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Processor {
    jar: String,
    classpath: Vec<String>,
    args: Vec<String>,
    outputs: HashMap<String, String>,
    sides: Option<Vec<String>>,
}

pub struct Install {
    pub id: String,
    pending: Option<Pending>,
}

struct Pending {
    installer: PathBuf,
    spec: InstallProfile,
}

fn read_entry(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Result<Vec<u8>> {
    let mut entry = zip.by_name(name).with_context(|| format!("kurulum paketinde {name} yok"))?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

fn extract_maven(zip: &mut zip::ZipArchive<std::fs::File>, libraries: &Path) -> Result<()> {
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(rel) = entry.enclosed_name() else { continue };
        let Ok(inner) = rel.strip_prefix("maven") else { continue };
        if entry.is_dir() {
            continue;
        }
        let out = libraries.join(inner);
        if std::fs::metadata(&out).is_ok_and(|m| m.len() == entry.size()) {
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::io::copy(&mut entry, &mut std::fs::File::create(&out)?)?;
    }
    Ok(())
}

fn version_dir(paths: &Paths, id: &str) -> PathBuf {
    paths.versions().join(id)
}

/// Unpacks the installer into the shared folders and returns the id it installs.
fn unpack(installer: &Path, paths: &Paths) -> Result<(String, Option<InstallProfile>)> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(installer)?).context("kurulum paketi bozuk")?;
    let profile: Value = serde_json::from_slice(&read_entry(&mut zip, "install_profile.json")?)?;

    if let Some(info) = profile.get("versionInfo") {
        // Pre-1.12 layout: the version JSON and the universal jar are all there is.
        let mut info = info.clone();
        let id = info["id"].as_str().ok_or_else(|| anyhow!("kurulum profili bozuk"))?.to_string();
        if let Some(libs) = info["libraries"].as_array_mut() {
            libs.retain(|l| l["clientreq"].as_bool() != Some(false));
        }
        write_file(&version_dir(paths, &id).join(format!("{id}.json")), &serde_json::to_vec(&info)?)?;

        let file = profile["install"]["filePath"].as_str().ok_or_else(|| anyhow!("kurulum profili bozuk"))?;
        let coord = profile["install"]["path"].as_str().ok_or_else(|| anyhow!("kurulum profili bozuk"))?;
        let target = paths.libraries().join(maven_path(coord).ok_or_else(|| anyhow!("kurulum profili bozuk"))?);
        write_file(&target, &read_entry(&mut zip, file)?)?;
        return Ok((id, None));
    }

    let json_name = profile["json"].as_str().unwrap_or("/version.json").trim_start_matches('/').to_string();
    let bytes = read_entry(&mut zip, &json_name)?;
    let version: Value = serde_json::from_slice(&bytes)?;
    let id = version["id"].as_str().ok_or_else(|| anyhow!("kurulum profili bozuk"))?.to_string();
    write_file(&version_dir(paths, &id).join(format!("{id}.json")), &bytes)?;
    extract_maven(&mut zip, &paths.libraries())?;
    Ok((id, Some(serde_json::from_value(profile)?)))
}

/// `force` redoes the patching even if it finished before, for "repair".
pub async fn begin(net: &Net, paths: &Paths, profile: &Profile, force: bool) -> Result<Install> {
    let version = match &profile.loader_version {
        Some(v) => v.clone(),
        None => latest(net, profile.loader, &profile.version).await?,
    };
    let key = format!("{}-{version}", display(profile.loader).to_lowercase());
    let id_file = paths.meta().join("installers").join(format!("{key}.id"));

    if let Ok(id) = std::fs::read_to_string(&id_file) {
        let marker = version_dir(paths, &id).join(INSTALLED_MARKER);
        if force {
            let _ = std::fs::remove_file(marker);
        } else if marker.exists() {
            return Ok(Install { id, pending: None });
        }
    }

    let installer = paths.meta().join("installers").join(format!("{key}.jar"));
    let mut failure = anyhow!("kurulum paketi bulunamadı");
    let mut found = installer.exists();
    if !found {
        for url in installer_urls(profile.loader, &profile.version, &version) {
            let d = Download { url, path: installer.clone(), sha1: None, size: None };
            match net.fetch(&d).await {
                Ok(()) => {
                    found = true;
                    break;
                }
                Err(e) => failure = e,
            }
        }
    }
    if !found {
        return Err(failure.context(format!("{} kurulum paketi indirilemedi", display(profile.loader))));
    }

    let (from, p) = (installer.clone(), paths.clone());
    let (id, spec) = tokio::task::spawn_blocking(move || unpack(&from, &p)).await??;
    write_file(&id_file, id.as_bytes())?;

    match spec {
        Some(spec) => Ok(Install { id, pending: Some(Pending { installer, spec }) }),
        None => {
            write_file(&version_dir(paths, &id).join(INSTALLED_MARKER), b"")?;
            let _ = tokio::fs::remove_file(&installer).await;
            Ok(Install { id, pending: None })
        }
    }
}

impl Install {
    /// Tools the patching step needs, on top of what the game itself needs.
    pub fn queue_libraries(&self, paths: &Paths, items: &mut Vec<Download>) -> Result<()> {
        let Some(pending) = &self.pending else { return Ok(()) };
        for lib in &pending.spec.libraries {
            let artifact = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref());
            let Some(a) = artifact.filter(|a| !a.url.is_empty()) else { continue };
            let rel = a.path.clone().or_else(|| maven_path(&lib.name))
                .ok_or_else(|| anyhow!("geçersiz kütüphane: {}", lib.name))?;
            items.push(Download {
                url: a.url.clone(),
                path: paths.libraries().join(rel),
                sha1: a.sha1.clone(),
                size: a.size,
            });
        }
        Ok(())
    }

    /// Runs the installer's client processors. Does nothing once installed.
    pub async fn finish(
        &self,
        paths: &Paths,
        java: &Path,
        client_jar: &Path,
        game: &str,
        loader: Loader,
        report: &Report,
    ) -> Result<()> {
        let Some(pending) = &self.pending else { return Ok(()) };
        let scratch = version_dir(paths, &self.id).join(".install");

        let vars = {
            let (installer, spec_data) = (pending.installer.clone(), collect_data(&pending.spec));
            let (libs, dir) = (paths.libraries(), scratch.clone());
            let mut vars = tokio::task::spawn_blocking(move || resolve_data(&spec_data, &installer, &libs, &dir)).await??;
            vars.insert("SIDE".into(), "client".into());
            vars.insert("MINECRAFT_JAR".into(), client_jar.to_string_lossy().into_owned());
            vars.insert("MINECRAFT_VERSION".into(), game.to_string());
            vars.insert("ROOT".into(), paths.root.to_string_lossy().into_owned());
            vars.insert("INSTALLER".into(), pending.installer.to_string_lossy().into_owned());
            vars.insert("LIBRARY_DIR".into(), paths.libraries().to_string_lossy().into_owned());
            vars
        };

        let steps: Vec<&Processor> = pending.spec.processors.iter()
            .filter(|p| p.sides.as_ref().is_none_or(|s| s.iter().any(|x| x == "client")))
            .collect();

        for (i, step) in steps.iter().enumerate() {
            stage(report, &format!("{} kuruluyor {}/{}", display(loader), i + 1, steps.len()));
            run_processor(step, &vars, paths, java).await
                .with_context(|| format!("{} kurulumu başarısız oldu", display(loader)))?;
        }

        write_file(&version_dir(paths, &self.id).join(INSTALLED_MARKER), b"")?;
        let _ = tokio::fs::remove_dir_all(&scratch).await;
        let _ = tokio::fs::remove_file(&pending.installer).await;
        Ok(())
    }
}

fn collect_data(spec: &InstallProfile) -> Vec<(String, String)> {
    spec.data.iter()
        .filter_map(|(k, v)| v.client.clone().map(|c| (k.clone(), c)))
        .collect()
}

/// Data values are `[maven coord]`, `'literal'` or `/path/inside/installer`.
fn resolve_data(data: &[(String, String)], installer: &Path, libs: &Path, scratch: &Path) -> Result<HashMap<String, String>> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(installer)?)?;
    let mut vars = HashMap::new();
    for (key, value) in data {
        let resolved = if let Some(path) = artifact_token(value, libs) {
            path
        } else if let Some(inner) = value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
            inner.to_string()
        } else if let Some(name) = value.strip_prefix('/') {
            let out = scratch.join(name.replace('/', "_"));
            write_file(&out, &read_entry(&mut zip, name)?)?;
            out.to_string_lossy().into_owned()
        } else {
            value.clone()
        };
        vars.insert(key.clone(), resolved);
    }
    Ok(vars)
}

fn artifact_token(value: &str, libs: &Path) -> Option<String> {
    let coord = value.strip_prefix('[')?.strip_suffix(']')?;
    Some(libs.join(maven_path(coord)?).to_string_lossy().into_owned())
}

fn expand(arg: &str, vars: &HashMap<String, String>, libs: &Path) -> String {
    if let Some(path) = artifact_token(arg, libs) {
        return path;
    }
    let token = Regex::new(r"\{([A-Z0-9_]+)\}").expect("static regex");
    token
        .replace_all(arg, |c: &regex::Captures| vars.get(&c[1]).cloned().unwrap_or_else(|| c[0].to_string()))
        .into_owned()
}

fn main_class(jar: &Path) -> Result<String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(jar)?)?;
    let text = String::from_utf8_lossy(&read_entry(&mut zip, "META-INF/MANIFEST.MF")?).into_owned();
    text.lines()
        .find_map(|l| l.strip_prefix("Main-Class:"))
        .map(|c| c.trim().to_string())
        .ok_or_else(|| anyhow!("Main-Class yok: {}", jar.display()))
}

fn outputs_ok(outputs: &[(PathBuf, String)]) -> bool {
    !outputs.is_empty()
        && outputs.iter().all(|(path, expected)| {
            std::fs::read(path).is_ok_and(|b| hex::encode(Sha1::digest(&b)).eq_ignore_ascii_case(expected))
        })
}

async fn run_processor(step: &Processor, vars: &HashMap<String, String>, paths: &Paths, java: &Path) -> Result<()> {
    let libs = paths.libraries();
    let outputs: Vec<(PathBuf, String)> = step.outputs.iter()
        .map(|(file, sha)| (PathBuf::from(expand(file, vars, &libs)), expand(sha, vars, &libs).replace('\'', "")))
        .collect();

    let check = outputs.clone();
    if tokio::task::spawn_blocking(move || outputs_ok(&check)).await? {
        return Ok(());
    }

    let lib_path = |coord: &str| -> Result<PathBuf> {
        Ok(libs.join(maven_path(coord).ok_or_else(|| anyhow!("geçersiz kütüphane: {coord}"))?))
    };
    let jar = lib_path(&step.jar)?;
    let mut classpath = vec![jar.to_string_lossy().into_owned()];
    for coord in &step.classpath {
        classpath.push(lib_path(coord)?.to_string_lossy().into_owned());
    }
    let jar_for_manifest = jar.clone();
    let main = tokio::task::spawn_blocking(move || main_class(&jar_for_manifest)).await??;
    let args: Vec<String> = step.args.iter().map(|a| expand(a, vars, &libs)).collect();

    let output = tokio::process::Command::new(java)
        .arg("-cp")
        .arg(classpath.join(";"))
        .arg(&main)
        .args(&args)
        .current_dir(&paths.root)
        .stdin(Stdio::null())
        .creation_flags(0x0800_0000)
        .kill_on_drop(true)
        .output()
        .await
        .context("kurulum aracı başlatılamadı")?;

    if !output.status.success() {
        let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        let tail: Vec<&str> = text.lines().rev().take(12).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        bail!("{main}: {}", tail.join("\n"));
    }
    if !outputs.is_empty() {
        let check = outputs.clone();
        if !tokio::task::spawn_blocking(move || outputs_ok(&check)).await? {
            bail!("{main}: çıktı dosyası doğrulanamadı");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neo_prefixes() {
        assert_eq!(neo_prefix("1.21.1").unwrap(), "21.1.");
        assert_eq!(neo_prefix("1.21").unwrap(), "21.0.");
        assert_eq!(neo_prefix("1.20.4").unwrap(), "20.4.");
        assert_eq!(neo_prefix("26.3").unwrap(), "26.3.0.");
        assert_eq!(neo_prefix("26.1.2").unwrap(), "26.1.2.");
        assert!(neo_prefix("24w14a").is_none());
    }

    #[test]
    fn newest_stable_beats_newer_beta() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(pick_newest_stable(v(&["21.1.1", "21.1.2", "21.1.3-beta"])).unwrap(), "21.1.2");
        assert_eq!(pick_newest_stable(v(&["21.1.1-beta", "21.1.2-beta"])).unwrap(), "21.1.2-beta");
        assert!(pick_newest_stable(vec![]).is_none());
    }

    #[test]
    fn expands_tokens_and_artifacts() {
        let vars = HashMap::from([("SIDE".to_string(), "client".to_string())]);
        let libs = Path::new("L");
        assert_eq!(expand("--side={SIDE}", &vars, libs), "--side=client");
        assert_eq!(expand("{UNKNOWN}", &vars, libs), "{UNKNOWN}");
        assert_eq!(expand("[a.b:c:1]", &vars, libs), Path::new("L").join("a/b/c/1/c-1.jar").to_string_lossy());
    }

    #[test]
    fn old_forge_tries_suffixed_coordinates() {
        let urls = installer_urls(Loader::Forge, "1.7.10", "10.13.4.1614");
        assert!(urls.iter().any(|u| u.contains("/1.7.10-10.13.4.1614-1.7.10/")));
    }
}
