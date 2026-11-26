//! A profile's installed content on disk: mods, resource packs and shaders.

use crate::store::{Kind, Source};
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};
use zip::ZipArchive;

const INDEX_FILE: &str = ".keykus-mods.json";
pub const DISABLED: &str = ".disabled";

// ---- Install index ---------------------------------------------------------

/// What the launcher knows about a file it downloaded.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub source: Source,
    pub project: String,
    pub version: String,
    pub file: String,
    pub title: String,
    pub slug: String,
    pub icon: String,
}

pub type Index = BTreeMap<String, Entry>;

pub fn index_key(source: Source, project: &str) -> String {
    format!("{}:{project}", source.as_str())
}

fn on_disk(dir: &Path, file: &str) -> bool {
    dir.join(file).exists() || dir.join(format!("{file}{DISABLED}")).exists()
}

pub fn read_index(dir: &Path) -> Index {
    let raw: BTreeMap<String, Value> = std::fs::read(dir.join(INDEX_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut index = Index::new();
    for (key, value) in raw {
        match value {
            // Earlier builds stored `modrinth project id -> file name`.
            Value::String(file) => {
                let entry = Entry { source: Source::Modrinth, project: key.clone(), file, ..Default::default() };
                index.insert(index_key(Source::Modrinth, &key), entry);
            }
            other => {
                if let Ok(entry) = serde_json::from_value::<Entry>(other) {
                    index.insert(key, entry);
                }
            }
        }
    }
    index.retain(|_, e| on_disk(dir, &e.file));
    index
}

pub fn write_index(dir: &Path, index: &Index) -> Result<()> {
    std::fs::write(dir.join(INDEX_FILE), serde_json::to_vec_pretty(index)?)?;
    Ok(())
}

// ---- Local files -----------------------------------------------------------

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LocalMod {
    pub file: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub size: u64,
    pub mod_id: String,
    pub source: Option<Source>,
    pub project: String,
    pub slug: String,
    pub icon: String,
}

/// Which loader a jar's metadata file was written for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Family {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

#[derive(Clone, Debug)]
pub struct ModMeta {
    pub family: Family,
    pub id: String,
    pub name: String,
    pub version: String,
    pub depends: Vec<String>,
    pub provides: Vec<String>,
}

/// A multi-loader jar has one entry per loader it supports.
#[derive(Clone, Debug, Default)]
pub struct JarInfo {
    pub metas: Vec<ModMeta>,
}

const MAX_NESTING: u8 = 3;

fn read_text<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> Option<String> {
    let mut bytes = Vec::new();
    zip.by_name(name).ok()?.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string())
}

/// Plenty of mods ship raw newlines inside JSON strings, which the real loaders tolerate.
fn lenient_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok().or_else(|| serde_json::from_str(&text.replace(['\n', '\r', '\t'], " ")).ok())
}

fn string_of(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// Ids carried by a jar embedded inside another jar.
fn nested_ids<R: Read + Seek>(zip: &mut ZipArchive<R>, path: &str, depth: u8) -> Vec<String> {
    if depth >= MAX_NESTING {
        return Vec::new();
    }
    let mut bytes = Vec::new();
    let Some(_) = zip.by_name(path).ok().and_then(|mut e| e.read_to_end(&mut bytes).ok()) else {
        return Vec::new();
    };
    let Ok(mut inner) = ZipArchive::new(Cursor::new(bytes)) else {
        return Vec::new();
    };
    parse_archive(&mut inner, depth + 1)
        .metas
        .into_iter()
        .flat_map(|m| std::iter::once(m.id).chain(m.provides))
        .collect()
}

fn fabric_meta<R: Read + Seek>(zip: &mut ZipArchive<R>, depth: u8) -> Option<ModMeta> {
    let v = lenient_json(&read_text(zip, "fabric.mod.json")?)?;
    let id = string_of(&v["id"]);
    let mut provides: Vec<String> = v["provides"].as_array().into_iter().flatten().map(string_of).collect();
    for jar in v["jars"].as_array().into_iter().flatten() {
        if let Some(file) = jar["file"].as_str() {
            provides.extend(nested_ids(zip, file, depth));
        }
    }
    let depends = v["depends"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    Some(ModMeta {
        family: Family::Fabric,
        name: v["name"].as_str().unwrap_or(&id).to_string(),
        version: string_of(&v["version"]),
        id,
        depends,
        provides,
    })
}

fn quilt_meta<R: Read + Seek>(zip: &mut ZipArchive<R>, depth: u8) -> Option<ModMeta> {
    let v = lenient_json(&read_text(zip, "quilt.mod.json")?)?;
    let q = &v["quilt_loader"];
    let id = string_of(&q["id"]);
    let id_of = |e: &Value| e.as_str().or(e["id"].as_str()).map(str::to_string);
    let mut provides: Vec<String> = q["provides"].as_array().into_iter().flatten().filter_map(id_of).collect();
    for jar in q["jars"].as_array().into_iter().flatten() {
        if let Some(file) = jar.as_str() {
            provides.extend(nested_ids(zip, file, depth));
        }
    }
    let depends = q["depends"].as_array().into_iter().flatten()
        .filter(|d| !d["optional"].as_bool().unwrap_or(false) && d.get("unless").is_none())
        .filter_map(id_of)
        .collect();
    Some(ModMeta {
        family: Family::Quilt,
        name: q["metadata"]["name"].as_str().unwrap_or(&id).to_string(),
        version: string_of(&q["version"]),
        id,
        depends,
        provides,
    })
}

fn forge_meta<R: Read + Seek>(zip: &mut ZipArchive<R>, file: &str, family: Family, depth: u8) -> Option<ModMeta> {
    let text = read_text(zip, file)?;
    let mut provides = Vec::new();
    if let Some(v) = read_text(zip, "META-INF/jarjar/metadata.json").and_then(|t| lenient_json(&t)) {
        for jar in v["jars"].as_array().into_iter().flatten() {
            if let Some(path) = jar["path"].as_str() {
                provides.extend(nested_ids(zip, path, depth));
            }
        }
    }

    let mut manifest_version = || {
        read_text(zip, "META-INF/MANIFEST.MF")?
            .lines()
            .find_map(|l| l.strip_prefix("Implementation-Version:").map(|v| v.trim().to_string()))
    };
    let clean_version = |v: String, fallback: Option<String>| {
        if v.contains("${") { fallback.unwrap_or_default() } else { v }
    };

    let Ok(parsed) = toml::from_str::<toml::Value>(&text) else {
        // Not valid TOML, but the two fields worth showing are usually still readable.
        let version = clean_version(toml_string(&text, "version").unwrap_or_default(), manifest_version());
        return Some(ModMeta {
            family,
            id: toml_string(&text, "modId").unwrap_or_default(),
            name: toml_string(&text, "displayName")?,
            version,
            depends: Vec::new(),
            provides,
        });
    };

    let mods = parsed.get("mods").and_then(|m| m.as_array())?;
    let first = mods.first()?;
    let field = |t: &toml::Value, k: &str| t.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let id = field(first, "modId");
    provides.extend(mods.iter().skip(1).map(|m| field(m, "modId")));

    let mut depends = Vec::new();
    if let Some(tables) = parsed.get("dependencies").and_then(|d| d.as_table()) {
        for list in tables.values().filter_map(|l| l.as_array()) {
            for dep in list {
                let required = dep.get("mandatory").and_then(|m| m.as_bool()).unwrap_or(false)
                    || field(dep, "type").eq_ignore_ascii_case("required");
                if required && !field(dep, "side").eq_ignore_ascii_case("server") {
                    depends.push(field(dep, "modId"));
                }
            }
        }
    }
    let display = field(first, "displayName");
    let version = clean_version(field(first, "version"), manifest_version());
    Some(ModMeta {
        family,
        name: if display.is_empty() { id.clone() } else { display },
        id,
        version,
        depends,
        provides,
    })
}

fn legacy_forge_meta<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Option<ModMeta> {
    // 1.12 and older; the file is either a bare list or wrapped in `modList`.
    let v = lenient_json(&read_text(zip, "mcmod.info")?)?;
    let first = v.get(0).or_else(|| v["modList"].get(0))?;
    Some(ModMeta {
        family: Family::Forge,
        id: string_of(&first["modid"]),
        name: first["name"].as_str()?.to_string(),
        version: string_of(&first["version"]).replace("${version}", ""),
        depends: Vec::new(),
        provides: Vec::new(),
    })
}

fn parse_archive<R: Read + Seek>(zip: &mut ZipArchive<R>, depth: u8) -> JarInfo {
    let mut metas = Vec::new();
    metas.extend(fabric_meta(zip, depth));
    metas.extend(quilt_meta(zip, depth));
    metas.extend(forge_meta(zip, "META-INF/neoforge.mods.toml", Family::NeoForge, depth));
    metas.extend(forge_meta(zip, "META-INF/mods.toml", Family::Forge, depth));
    if metas.is_empty() {
        metas.extend(legacy_forge_meta(zip));
    }
    JarInfo { metas }
}

type JarCache = Mutex<HashMap<PathBuf, (u64, SystemTime, Arc<JarInfo>)>>;
static JAR_CACHE: LazyLock<JarCache> = LazyLock::new(Default::default);

/// Parsed metadata of a jar; opening hundreds of zips on every view would be noticeable.
pub fn jar_info(path: &Path) -> Arc<JarInfo> {
    let stamp = std::fs::metadata(path).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
    if let Some((len, modified)) = stamp {
        if let Some((l, m, info)) = JAR_CACHE.lock().unwrap().get(path) {
            if *l == len && *m == modified {
                return info.clone();
            }
        }
    }
    let info = Arc::new(
        std::fs::File::open(path)
            .ok()
            .and_then(|f| ZipArchive::new(f).ok())
            .map(|mut z| parse_archive(&mut z, 0))
            .unwrap_or_default(),
    );
    if let Some((len, modified)) = stamp {
        JAR_CACHE.lock().unwrap().insert(path.to_path_buf(), (len, modified, info.clone()));
    }
    info
}

/// Every enabled jar with its metadata, for the pre-launch check.
pub fn enabled_jars(dir: &Path) -> Vec<(String, JarInfo)> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            file.ends_with(".jar").then(|| ((*jar_info(&e.path())).clone(), file))
        })
        .map(|(info, file)| (file, info))
        .collect()
}

/// First quoted value of `key = "value"`, skipping look-alikes such as `loaderVersion`.
fn toml_string(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (k, v) = line.trim().split_once('=')?;
        if k.trim() != key {
            return None;
        }
        let v = v.trim();
        let quote = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        v[1..].split(quote).next().map(str::to_string)
    })
}

fn extension(kind: Kind) -> &'static str {
    if kind == Kind::Mod { ".jar" } else { ".zip" }
}

pub fn list(dir: &Path, kind: Kind) -> Vec<LocalMod> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let index = read_index(dir);
    let by_file: HashMap<&str, &Entry> = index.values().map(|e| (e.file.as_str(), e)).collect();
    let ext = extension(kind);
    let disabled_ext = format!("{ext}{DISABLED}");

    let mut mods: Vec<LocalMod> = entries
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let enabled = file.ends_with(ext);
            if !enabled && !file.ends_with(&disabled_ext) {
                return None;
            }
            let plain = file.trim_end_matches(DISABLED);
            let known = by_file.get(plain).copied();
            let info = if kind == Kind::Mod { Some(jar_info(&e.path())) } else { None };
            let meta = info.as_ref().and_then(|i| i.metas.first());
            let stem = plain.trim_end_matches(ext).to_string();
            let name = meta.map(|m| m.name.clone())
                .or_else(|| known.filter(|k| !k.title.is_empty()).map(|k| k.title.clone()))
                .unwrap_or(stem);
            Some(LocalMod {
                size: e.metadata().map(|m| m.len()).unwrap_or(0),
                name,
                version: meta.map(|m| m.version.clone()).unwrap_or_default(),
                enabled,
                mod_id: meta.map(|m| m.id.clone()).unwrap_or_default(),
                source: known.map(|k| k.source),
                project: known.map(|k| k.project.clone()).unwrap_or_default(),
                slug: known.map(|k| k.slug.clone()).unwrap_or_default(),
                icon: known.map(|k| k.icon.clone()).unwrap_or_default(),
                file,
            })
        })
        .collect();
    mods.sort_by_key(|m| m.name.to_lowercase());
    mods
}

pub fn count_enabled(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|it| it.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".jar")).count())
        .unwrap_or(0)
}

/// A remote file name made safe to use as a local one.
pub fn safe_name(name: &str) -> String {
    name.chars().map(|c| if "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect()
}

/// Rejects anything that could step outside the content folder.
pub fn safe_child(dir: &Path, file: &str) -> Result<PathBuf> {
    let name = Path::new(file).file_name().and_then(|n| n.to_str());
    let plain = file.strip_suffix(DISABLED).unwrap_or(file);
    if name != Some(file) || !(plain.ends_with(".jar") || plain.ends_with(".zip")) {
        return Err(anyhow!("geçersiz dosya adı"));
    }
    Ok(dir.join(file))
}

pub fn toggle(dir: &Path, file: &str) -> Result<()> {
    let from = safe_child(dir, file)?;
    let target = match file.strip_suffix(DISABLED) {
        Some(stem) => stem.to_string(),
        None => format!("{file}{DISABLED}"),
    };
    std::fs::rename(from, dir.join(target))?;
    Ok(())
}

pub fn remove(dir: &Path, file: &str) -> Result<()> {
    std::fs::remove_file(safe_child(dir, file)?)?;
    Ok(())
}

pub fn add_files(dir: &Path, kind: Kind, files: &[PathBuf]) -> Result<usize> {
    std::fs::create_dir_all(dir)?;
    let wanted = extension(kind).trim_start_matches('.');
    let mut added = 0;
    // Dropped files are copied by their own names, which are the user's own.
    for src in files {
        let matches = src.extension().is_some_and(|e| e.eq_ignore_ascii_case(wanted));
        if let (true, Some(name)) = (matches, src.file_name()) {
            std::fs::copy(src, dir.join(name))?;
            added += 1;
        }
    }
    Ok(added)
}

// ---- Undoing an update -----------------------------------------------------

const OLD_DIR: &str = ".keykus-old";
const OLD_MANIFEST: &str = "last.json";
/// Updates closer together than this are one batch for "undo".
const ROLLBACK_WINDOW: Duration = Duration::from_secs(3600);

#[derive(Serialize, Deserialize)]
struct Replaced {
    key: String,
    old: Entry,
    on_disk: String,
    new_file: String,
}

fn read_replaced(dir: &Path) -> Vec<Replaced> {
    std::fs::read(dir.join(OLD_DIR).join(OLD_MANIFEST))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Moves a file about to be replaced aside; returns whether it was disabled.
pub fn stash_for_undo(dir: &Path, key: &str, old: &Entry, new_file: &str) -> Result<bool> {
    let store = dir.join(OLD_DIR);
    let manifest = store.join(OLD_MANIFEST);
    let stale = std::fs::metadata(&manifest)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > ROLLBACK_WINDOW);
    if stale {
        std::fs::remove_dir_all(&store)?;
    }
    std::fs::create_dir_all(&store)?;

    let disabled_name = format!("{}{DISABLED}", old.file);
    let was_disabled = dir.join(&disabled_name).exists();
    let on_disk = if was_disabled { disabled_name } else { old.file.clone() };
    if dir.join(&on_disk).exists() {
        std::fs::rename(dir.join(&on_disk), store.join(&on_disk))?;
    }

    let mut records = read_replaced(dir);
    records.push(Replaced { key: key.to_string(), old: old.clone(), on_disk, new_file: new_file.to_string() });
    std::fs::write(manifest, serde_json::to_vec_pretty(&records)?)?;
    Ok(was_disabled)
}

pub fn can_undo(dir: &Path) -> bool {
    !read_replaced(dir).is_empty()
}

/// Restores what the last batch of updates replaced; returns how many files came back.
pub fn undo_last_update(dir: &Path) -> Result<usize> {
    let records = read_replaced(dir);
    let store = dir.join(OLD_DIR);
    let mut index = read_index(dir);
    for r in records.iter().rev() {
        let _ = std::fs::remove_file(dir.join(&r.new_file));
        let _ = std::fs::remove_file(dir.join(format!("{}{DISABLED}", r.new_file)));
        std::fs::rename(store.join(&r.on_disk), dir.join(&r.on_disk))?;
        index.insert(r.key.clone(), r.old.clone());
    }
    write_index(dir, &index)?;
    std::fs::remove_dir_all(&store)?;
    Ok(records.len())
}

// ---- Same mod, different source --------------------------------------------

/// Reduces a title or slug to a comparable form:
/// `Just Enough Items (JEI)`, `just-enough-items` and `JustEnoughItems [Fabric]` all match.
pub fn normalize(name: &str) -> String {
    let mut depth = 0;
    let mut out = String::new();
    for c in name.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            c if depth == 0 && c.is_alphanumeric() => out.extend(c.to_lowercase()),
            _ => {}
        }
    }
    for suffix in ["neoforge", "fabric", "forge", "quilt", "mod"] {
        if out.len() > suffix.len() + 2 {
            if let Some(stem) = out.strip_suffix(suffix) {
                out = stem.to_string();
                break;
            }
        }
    }
    out
}

fn usable(key: &str) -> bool {
    key.chars().count() >= 3
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Duplicate {
    pub title: String,
    pub file: String,
    pub source: Option<Source>,
}

fn local_names(m: &LocalMod) -> Vec<String> {
    [m.mod_id.as_str(), m.name.as_str(), m.slug.as_str()]
        .iter()
        .map(|s| normalize(s))
        .filter(|s| usable(s))
        .collect()
}

/// Finds an installed file that looks like the same mod but isn't this exact project.
pub fn find_duplicate(installed: &[LocalMod], source: Source, project: &str, slug: &str, title: &str) -> Option<Duplicate> {
    let wanted: Vec<String> = [slug, title].iter().map(|s| normalize(s)).filter(|s| usable(s)).collect();
    installed
        .iter()
        .filter(|m| !(m.source == Some(source) && m.project == project))
        .find(|m| local_names(m).iter().any(|n| wanted.contains(n)))
        .map(|m| Duplicate { title: m.name.clone(), file: m.file.clone(), source: m.source })
}

/// `normalized name -> origin`, for labelling search results in one pass.
pub fn installed_names(installed: &[LocalMod]) -> HashMap<String, Option<Source>> {
    let mut names = HashMap::new();
    for m in installed {
        for n in local_names(m) {
            names.insert(n, m.source);
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(name: &str, id: &str, source: Option<Source>, project: &str) -> LocalMod {
        LocalMod {
            file: format!("{id}.jar"), name: name.into(), version: String::new(), enabled: true, size: 0,
            mod_id: id.into(), source, project: project.into(), slug: String::new(), icon: String::new(),
        }
    }

    #[test]
    fn normalize_unifies_naming_styles() {
        assert_eq!(normalize("Just Enough Items (JEI)"), "justenoughitems");
        assert_eq!(normalize("just-enough-items"), "justenoughitems");
        assert_eq!(normalize("Sodium [Fabric]"), "sodium");
        assert_eq!(normalize("Sodium Fabric"), "sodium");
        assert_eq!(normalize("Fabric API"), "fabricapi");
        assert_eq!(normalize("Forge"), "forge");
    }

    #[test]
    fn same_mod_from_other_source_is_a_duplicate() {
        let installed = vec![local("Sodium", "sodium", Some(Source::Modrinth), "AANobbMI")];
        let dup = find_duplicate(&installed, Source::CurseForge, "394468", "sodium", "Sodium").unwrap();
        assert_eq!(dup.source, Some(Source::Modrinth));
    }

    #[test]
    fn same_project_is_not_a_duplicate() {
        let installed = vec![local("Sodium", "sodium", Some(Source::Modrinth), "AANobbMI")];
        assert!(find_duplicate(&installed, Source::Modrinth, "AANobbMI", "sodium", "Sodium").is_none());
    }

    #[test]
    fn manually_added_jar_counts() {
        let installed = vec![local("Just Enough Items", "jei", None, "")];
        assert!(find_duplicate(&installed, Source::Modrinth, "x", "jei", "Just Enough Items (JEI)").is_some());
    }

    #[test]
    fn similar_but_different_mods_do_not_match() {
        let installed = vec![local("Sodium", "sodium", Some(Source::Modrinth), "a")];
        assert!(find_duplicate(&installed, Source::Modrinth, "b", "sodium-extra", "Sodium Extra").is_none());
    }

    #[test]
    fn old_index_format_is_migrated() {
        let dir = std::env::temp_dir().join(format!("keykus-index-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.jar"), b"x").unwrap();
        std::fs::write(dir.join(INDEX_FILE), br#"{"AANobbMI":"a.jar","gone":"missing.jar"}"#).unwrap();
        let index = read_index(&dir);
        assert_eq!(index.len(), 1);
        assert_eq!(index["modrinth:AANobbMI"].file, "a.jar");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn write_jar(path: &Path, files: &[(&str, &[u8])]) {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, data) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keykus-{tag}-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fabric_metadata_reads_depends_and_nested_jars() {
        let dir = temp_dir("fabric");
        let inner = dir.join("inner.jar");
        write_jar(&inner, &[("fabric.mod.json", br#"{"id":"fabric-screen-api-v1","version":"1"}"#)]);
        let inner_bytes = std::fs::read(&inner).unwrap();
        let outer = dir.join("outer.jar");
        write_jar(&outer, &[
            ("fabric.mod.json", b"{\"id\":\"fabric-api\",\"name\":\"Fabric\nAPI\",\"version\":\"1\",\"depends\":{\"minecraft\":\"*\"},\"jars\":[{\"file\":\"META-INF/jars/in.jar\"}]}"),
            ("META-INF/jars/in.jar", &inner_bytes),
        ]);
        let info = jar_info(&outer);
        assert_eq!(info.metas[0].family, Family::Fabric);
        assert_eq!(info.metas[0].depends, vec!["minecraft"]);
        assert_eq!(info.metas[0].provides, vec!["fabric-screen-api-v1"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn forge_metadata_reads_required_dependencies() {
        let dir = temp_dir("forge");
        let jar = dir.join("a.jar");
        let toml = r#"
modLoader="javafml"
loaderVersion="[47,)"
[[mods]]
modId="jei"
version="1.2.3"
displayName="Just Enough Items"
[[dependencies.jei]]
modId="forge"
mandatory=true
side="BOTH"
[[dependencies.jei]]
modId="geckolib"
type="required"
[[dependencies.jei]]
modId="serveronly"
mandatory=true
side="SERVER"
[[dependencies.jei]]
modId="nice"
mandatory=false
"#;
        write_jar(&jar, &[("META-INF/mods.toml", toml.as_bytes())]);
        let info = jar_info(&jar);
        assert_eq!(info.metas[0].family, Family::Forge);
        assert_eq!(info.metas[0].name, "Just Enough Items");
        assert_eq!(info.metas[0].depends, vec!["forge", "geckolib"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn undo_restores_the_replaced_file() {
        let dir = temp_dir("undo");
        std::fs::write(dir.join("new.jar"), b"new").unwrap();
        std::fs::write(dir.join("old.jar"), b"old").unwrap();
        let old = Entry { source: Source::Modrinth, project: "p".into(), version: "1".into(), file: "old.jar".into(), ..Default::default() };

        assert!(!stash_for_undo(&dir, "modrinth:p", &old, "new.jar").unwrap());
        assert!(!dir.join("old.jar").exists());
        assert!(can_undo(&dir));

        assert_eq!(undo_last_update(&dir).unwrap(), 1);
        assert_eq!(std::fs::read(dir.join("old.jar")).unwrap(), b"old");
        assert!(!dir.join("new.jar").exists());
        assert_eq!(read_index(&dir)["modrinth:p"].version, "1");
        assert!(!can_undo(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_mods_toml_fields() {
        let text = "modLoader=\"javafml\"\nloaderVersion=\"[47,)\"\n[[mods]]\nmodId=\"jei\"\nversion=\"${file.jarVersion}\" #c\ndisplayName = 'Just Enough Items'\n";
        assert_eq!(toml_string(text, "displayName").unwrap(), "Just Enough Items");
        assert_eq!(toml_string(text, "version").unwrap(), "${file.jarVersion}");
        assert!(toml_string(text, "missing").is_none());
    }

    #[test]
    fn safe_child_blocks_traversal() {
        let dir = Path::new("mods");
        assert!(safe_child(dir, "a.jar").is_ok());
        assert!(safe_child(dir, "a.jar.disabled").is_ok());
        assert!(safe_child(dir, "pack.zip").is_ok());
        assert!(safe_child(dir, "../a.jar").is_err());
        assert!(safe_child(dir, "..\\a.jar").is_err());
        assert!(safe_child(dir, "a.exe").is_err());
    }
}
