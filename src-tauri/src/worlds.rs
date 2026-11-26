//! Saved worlds of a profile: details, backups and restore.

use anyhow::{anyhow, Result};
use base64::Engine;
use fastnbt::Value;
use flate2::read::GzDecoder;
use serde::Serialize;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct World {
    pub folder: String,
    pub name: String,
    pub icon: Option<String>,
    pub last_played: u64,
    pub mode: Option<String>,
    pub hardcore: bool,
    pub version: Option<String>,
    /// As text: seeds don't fit in a JavaScript number.
    pub seed: Option<String>,
    pub size: u64,
}

#[derive(Default)]
struct LevelInfo {
    name: Option<String>,
    mode: Option<String>,
    hardcore: bool,
    version: Option<String>,
    last_played: Option<u64>,
    seed: Option<i64>,
}

fn as_i64(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Byte(n) => Some(*n as i64),
        Value::Short(n) => Some(*n as i64),
        Value::Int(n) => Some(*n as i64),
        Value::Long(n) => Some(*n),
        _ => None,
    }
}

fn parse_level(bytes: &[u8]) -> Option<LevelInfo> {
    let mut raw = Vec::new();
    GzDecoder::new(bytes).read_to_end(&mut raw).ok()?;
    let root: Value = fastnbt::from_bytes(&raw).ok()?;
    let Value::Compound(root) = root else { return None };
    let Value::Compound(data) = root.get("Data")? else { return None };

    let text = |v: Option<&Value>| match v {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let mode = as_i64(data.get("GameType")).map(|m| {
        match m {
            1 => "Yaratıcı",
            2 => "Macera",
            3 => "İzleyici",
            _ => "Hayatta kalma",
        }
        .to_string()
    });
    let version = match data.get("Version") {
        Some(Value::Compound(v)) => text(v.get("Name")),
        _ => None,
    };
    Some(LevelInfo {
        name: text(data.get("LevelName")),
        mode,
        hardcore: as_i64(data.get("hardcore")).unwrap_or(0) != 0,
        version,
        last_played: as_i64(data.get("LastPlayed")).map(|ms| (ms.max(0) / 1000) as u64),
        // 1.16 moved the seed into the world generation settings.
        seed: match data.get("WorldGenSettings") {
            Some(Value::Compound(g)) => as_i64(g.get("seed")),
            _ => None,
        }
        .or_else(|| as_i64(data.get("RandomSeed"))),
    })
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

pub(crate) fn read_world(dir: &Path, folder: String) -> Option<World> {
    let level = dir.join("level.dat");
    let meta = std::fs::metadata(&level).ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    let info = std::fs::read(&level).ok().and_then(|b| parse_level(&b)).unwrap_or_default();
    let icon = std::fs::read(dir.join("icon.png")).ok().map(|b| {
        format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(b))
    });
    Some(World {
        name: info.name.filter(|n| !n.is_empty()).unwrap_or_else(|| folder.clone()),
        folder,
        icon,
        last_played: info.last_played.filter(|t| *t > 0).unwrap_or(modified),
        mode: info.mode,
        hardcore: info.hardcore,
        version: info.version,
        seed: info.seed.map(|s| s.to_string()),
        size: dir_size(dir),
    })
}

pub fn list(saves: &Path) -> Vec<World> {
    let Ok(entries) = std::fs::read_dir(saves) else {
        return Vec::new();
    };
    let mut worlds: Vec<World> = entries
        .flatten()
        .filter_map(|e| read_world(&e.path(), e.file_name().to_string_lossy().into_owned()))
        .collect();
    worlds.sort_by_key(|w| std::cmp::Reverse(w.last_played));
    worlds
}

/// Resolves a world folder name, refusing anything that isn't a direct child of `saves`.
pub fn resolve(saves: &Path, folder: &str) -> Result<PathBuf> {
    let name = Path::new(folder).file_name().and_then(|n| n.to_str());
    if name != Some(folder) || folder == ".." || folder == "." {
        return Err(anyhow!("geçersiz dünya adı"));
    }
    Ok(saves.join(folder))
}

pub fn delete(saves: &Path, folder: &str) -> Result<()> {
    let dir = resolve(saves, folder)?;
    if !dir.join("level.dat").exists() {
        return Err(anyhow!("dünya bulunamadı"));
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

/// Gives a world a new name, as the game's own "Edit" screen does: only `LevelName` in level.dat changes.
pub fn rename(saves: &Path, folder: &str, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(anyhow!("dünya adı 1 ile 64 karakter arasında olmalı"));
    }
    let level = resolve(saves, folder)?.join("level.dat");
    let packed = std::fs::read(&level).map_err(|_| anyhow!("dünya bulunamadı"))?;
    let mut raw = Vec::new();
    GzDecoder::new(packed.as_slice()).read_to_end(&mut raw)?;
    let mut root: Value = fastnbt::from_bytes(&raw)?;
    match &mut root {
        Value::Compound(top) => match top.get_mut("Data") {
            Some(Value::Compound(data)) => {
                data.insert("LevelName".to_string(), Value::String(name.to_string()));
            }
            _ => return Err(anyhow!("level.dat okunamadı")),
        },
        _ => return Err(anyhow!("level.dat okunamadı")),
    }
    let bytes = fastnbt::to_bytes(&root)?;
    // Refuse to write unless the file reads back exactly as intended.
    let check: Value = fastnbt::from_bytes(&bytes)?;
    if check != root {
        return Err(anyhow!("level.dat güvenle yazılamadı, dokunulmadı"));
    }
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gz, &bytes)?;
    let packed_new = gz.finish()?;
    std::fs::copy(&level, level.with_file_name("level.dat_keykus"))?;
    let tmp = level.with_file_name("level.dat.tmp");
    std::fs::write(&tmp, packed_new)?;
    std::fs::rename(tmp, &level)?;
    Ok(())
}

// ---- Backups ---------------------------------------------------------------

const SEPARATOR: &str = "__";
/// Automatic backups kept per world; manual ones are never pruned.
const AUTO_KEEP: usize = 5;
const AUTO_MARK: &str = "auto";

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub file: String,
    pub world: String,
    pub created: u64,
    pub size: u64,
    pub automatic: bool,
}

fn add_dir(zip: &mut zip::ZipWriter<File>, root: &Path, dir: &Path, options: zip::write::SimpleFileOptions) -> Result<()> {
    for entry in std::fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            add_dir(zip, root, &path, options)?;
            continue;
        }
        // The game holds this open while the world is loaded; it carries no data.
        if entry.file_name() == "session.lock" {
            continue;
        }
        let rel = path.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
        zip.start_file(rel, options)?;
        std::io::copy(&mut File::open(&path)?, zip)?;
    }
    Ok(())
}

fn parse_backup(entry: &std::fs::DirEntry) -> Option<Backup> {
    let file = entry.file_name().to_string_lossy().into_owned();
    let stem = file.strip_suffix(".zip")?;
    let mut parts = stem.rsplitn(3, SEPARATOR);
    let (last, middle) = (parts.next()?, parts.next()?);
    let (world, created, automatic) = match parts.next() {
        Some(world) if last == AUTO_MARK => (world.to_string(), middle.parse().ok()?, true),
        _ => {
            // `<world>__<secs>`, where the world name may itself contain the separator.
            let (world, secs) = stem.rsplit_once(SEPARATOR)?;
            (world.to_string(), secs.parse().ok()?, false)
        }
    };
    Some(Backup { file, world, created, size: entry.metadata().ok()?.len(), automatic })
}

pub fn list_backups(dir: &Path) -> Vec<Backup> {
    let mut out: Vec<Backup> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| parse_backup(&e))
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(b.created));
    out
}

fn write_zip(source: &Path, target: &Path) -> Result<()> {
    let mut zip = zip::ZipWriter::new(File::create(target)?);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    add_dir(&mut zip, source, source, options)?;
    zip.finish()?;
    Ok(())
}

fn write_backup(saves: &Path, folder: &str, dir: &Path, automatic: bool) -> Result<Backup> {
    let source = resolve(saves, folder)?;
    if !source.join("level.dat").exists() {
        return Err(anyhow!("dünya bulunamadı"));
    }
    std::fs::create_dir_all(dir)?;
    let created = crate::store::now_secs();
    let suffix = if automatic { format!("{SEPARATOR}{AUTO_MARK}") } else { String::new() };
    let file = format!("{folder}{SEPARATOR}{created}{suffix}.zip");
    let target = dir.join(&file);
    let partial = target.with_extension("part");

    write_zip(&source, &partial)?;
    std::fs::rename(&partial, &target)?;

    let size = std::fs::metadata(&target)?.len();
    Ok(Backup { file, world: folder.to_string(), created, size, automatic })
}

pub fn backup(saves: &Path, folder: &str, dir: &Path) -> Result<Backup> {
    write_backup(saves, folder, dir, false)
}

/// Backs up the most recently played world if it changed since its last backup.
pub fn auto_backup(saves: &Path, dir: &Path) -> Result<Option<Backup>> {
    let Some(world) = list(saves).into_iter().next() else {
        return Ok(None);
    };
    let level = resolve(saves, &world.folder)?.join("level.dat");
    let changed = std::fs::metadata(level)?.modified()?.duration_since(UNIX_EPOCH)?.as_secs();
    let existing = list_backups(dir);
    if existing.iter().any(|b| b.world == world.folder && b.created >= changed) {
        return Ok(None);
    }

    let made = write_backup(saves, &world.folder, dir, true)?;
    let automatic: Vec<&Backup> = existing.iter().filter(|b| b.automatic && b.world == world.folder).collect();
    for old in automatic.iter().skip(AUTO_KEEP.saturating_sub(1)) {
        let _ = std::fs::remove_file(dir.join(&old.file));
    }
    Ok(Some(made))
}

fn backup_path(dir: &Path, file: &str) -> Result<PathBuf> {
    let name = Path::new(file).file_name().and_then(|n| n.to_str());
    if name != Some(file) || !file.ends_with(".zip") {
        return Err(anyhow!("geçersiz yedek adı"));
    }
    Ok(dir.join(file))
}

/// Restores into a new folder, so the current world is never overwritten.
pub fn restore(dir: &Path, file: &str, saves: &Path) -> Result<String> {
    let path = backup_path(dir, file)?;
    let entry_name = file.strip_suffix(".zip").unwrap_or(file);
    let world = entry_name.rsplit_once(SEPARATOR).map_or(entry_name, |(w, last)| {
        if last == AUTO_MARK { w.rsplit_once(SEPARATOR).map_or(w, |(x, _)| x) } else { w }
    });

    let folder = (1..)
        .map(|n| format!("{world} (yedek {n})"))
        .find(|name| !saves.join(name).exists())
        .expect("unbounded range");
    let target = saves.join(&folder);
    std::fs::create_dir_all(&target)?;

    unpack(&mut zip::ZipArchive::new(File::open(path)?)?, Path::new(""), &target)?;
    Ok(folder)
}

/// Extracts everything under `prefix` into `target`; entries escaping the archive are skipped.
fn unpack(zip: &mut zip::ZipArchive<File>, prefix: &Path, target: &Path) -> Result<()> {
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(name) = entry.enclosed_name() else { continue };
        let Ok(rel) = name.strip_prefix(prefix) else { continue };
        if entry.is_dir() || rel.as_os_str().is_empty() {
            continue;
        }
        let out = target.join(rel);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::io::copy(&mut entry, &mut File::create(out)?)?;
    }
    Ok(())
}

// ---- Moving worlds around --------------------------------------------------

pub(crate) fn free_folder(saves: &Path, base: &str) -> String {
    let base: String = base.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
    let base = base.trim().trim_end_matches('.');
    let base = if base.is_empty() { "Dünya" } else { base };
    std::iter::once(base.to_string())
        .chain((2..).map(|n| format!("{base} ({n})")))
        .find(|name| !saves.join(name).exists())
        .expect("unbounded range")
}

/// Accepts a world zipped at its root or inside folders, as most download sites do.
pub fn import_zip(path: &Path, saves: &Path) -> Result<String> {
    let mut zip = zip::ZipArchive::new(File::open(path)?).map_err(|_| anyhow!("Bu dosya okunamadı"))?;
    let level = zip
        .file_names()
        .filter(|n| n.rsplit('/').next() == Some("level.dat"))
        .min_by_key(|n| n.matches('/').count())
        .map(str::to_string)
        .ok_or_else(|| anyhow!("Bu zip bir Minecraft dünyası değil"))?;
    let prefix = Path::new(level.strip_suffix("level.dat").unwrap_or("")).to_path_buf();
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let base = prefix.file_name().map_or(stem, |n| n.to_string_lossy().into_owned());
    let folder = free_folder(saves, &base);
    let target = saves.join(&folder);
    std::fs::create_dir_all(&target)?;
    if let Err(e) = unpack(&mut zip, &prefix, &target) {
        let _ = std::fs::remove_dir_all(&target);
        return Err(e);
    }
    Ok(folder)
}

pub(crate) fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)?.flatten() {
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type()?.is_dir() {
            copy_tree(&source, &target)?;
        } else if entry.file_name() != "session.lock" {
            std::fs::copy(source, target)?;
        }
    }
    Ok(())
}

pub fn copy_to(saves: &Path, folder: &str, other_saves: &Path) -> Result<String> {
    let source = resolve(saves, folder)?;
    if !source.join("level.dat").exists() {
        return Err(anyhow!("dünya bulunamadı"));
    }
    let name = free_folder(other_saves, folder);
    copy_tree(&source, &other_saves.join(&name))?;
    Ok(name)
}

pub fn export_zip(saves: &Path, folder: &str, target: &Path) -> Result<()> {
    let source = resolve(saves, folder)?;
    if !source.join("level.dat").exists() {
        return Err(anyhow!("dünya bulunamadı"));
    }
    let mut partial = target.as_os_str().to_owned();
    partial.push(".part");
    write_zip(&source, Path::new(&partial))?;
    std::fs::rename(partial, target)?;
    Ok(())
}

// ---- Data packs ------------------------------------------------------------

#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DataPack {
    pub file: String,
    pub size: u64,
}

fn datapack_dir(saves: &Path, folder: &str) -> Result<PathBuf> {
    Ok(resolve(saves, folder)?.join("datapacks"))
}

pub fn list_datapacks(saves: &Path, folder: &str) -> Result<Vec<DataPack>> {
    let mut packs: Vec<DataPack> = std::fs::read_dir(datapack_dir(saves, folder)?)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let meta = e.metadata().ok()?;
            let is_pack = if meta.is_dir() { e.path().join("pack.mcmeta").exists() } else { file.ends_with(".zip") };
            is_pack.then_some(DataPack { file, size: meta.len() })
        })
        .collect();
    packs.sort_by_key(|p| p.file.to_lowercase());
    Ok(packs)
}

pub fn add_datapack(saves: &Path, folder: &str, source: &Path) -> Result<()> {
    let is_pack = File::open(source)
        .ok()
        .and_then(|f| zip::ZipArchive::new(f).ok())
        .is_some_and(|mut zip| zip.by_name("pack.mcmeta").is_ok());
    if !is_pack {
        return Err(anyhow!("Bu dosya bir veri paketi değil"));
    }
    let dir = datapack_dir(saves, folder)?;
    std::fs::create_dir_all(&dir)?;
    let name = source.file_name().ok_or_else(|| anyhow!("geçersiz dosya"))?;
    std::fs::copy(source, dir.join(name))?;
    Ok(())
}

pub fn remove_datapack(saves: &Path, folder: &str, file: &str) -> Result<()> {
    let path = resolve(&datapack_dir(saves, folder)?, file)?;
    if path.is_dir() {
        std::fs::remove_dir_all(path)?;
    } else {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

pub fn delete_backup(dir: &Path, file: &str) -> Result<()> {
    std::fs::remove_file(backup_path(dir, file)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::GzEncoder, Compression};
    use std::collections::HashMap;
    use std::io::Write;

    fn level_dat(name: &str, game_type: i32, hardcore: i8) -> Vec<u8> {
        let data = Value::Compound(HashMap::from([
            ("LevelName".to_string(), Value::String(name.to_string())),
            ("GameType".to_string(), Value::Int(game_type)),
            ("hardcore".to_string(), Value::Byte(hardcore)),
            ("LastPlayed".to_string(), Value::Long(1_700_000_000_000)),
            ("Version".to_string(), Value::Compound(HashMap::from([("Name".to_string(), Value::String("1.21.1".to_string()))]))),
        ]));
        let root = Value::Compound(HashMap::from([("Data".to_string(), data)]));
        let raw = fastnbt::to_bytes(&root).unwrap();
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&raw).unwrap();
        gz.finish().unwrap()
    }

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keykus-world-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_world(saves: &Path, folder: &str, name: &str) {
        let w = saves.join(folder);
        std::fs::create_dir_all(w.join("region")).unwrap();
        std::fs::write(w.join("level.dat"), level_dat(name, 1, 0)).unwrap();
        std::fs::write(w.join("region").join("r.0.0.mca"), b"chunks").unwrap();
        std::fs::write(w.join("session.lock"), b"x").unwrap();
    }

    #[test]
    fn level_dat_details_are_read() {
        let info = parse_level(&level_dat("Kale", 1, 1)).unwrap();
        assert_eq!(info.name.as_deref(), Some("Kale"));
        assert_eq!(info.mode.as_deref(), Some("Yaratıcı"));
        assert!(info.hardcore);
        assert_eq!(info.version.as_deref(), Some("1.21.1"));
        assert_eq!(info.last_played, Some(1_700_000_000));
    }

    #[test]
    fn renaming_changes_only_the_name_and_keeps_a_copy() {
        let root = temp();
        let w = root.join("w1");
        std::fs::create_dir_all(&w).unwrap();
        // Shaped like a real level.dat: nested settings, arrays and an empty list.
        let data = Value::Compound(HashMap::from([
            ("LevelName".to_string(), Value::String("Eski".to_string())),
            ("GameType".to_string(), Value::Int(0)),
            ("WorldGenSettings".to_string(), Value::Compound(HashMap::from([
                ("seed".to_string(), Value::Long(-4_172_144_997_902_289_642)),
                ("generate_features".to_string(), Value::Byte(1)),
            ]))),
            ("ScheduledEvents".to_string(), Value::List(vec![])),
            ("DataPacks".to_string(), Value::Compound(HashMap::from([
                ("Enabled".to_string(), Value::List(vec![Value::String("vanilla".to_string())])),
            ]))),
            ("WanderingTraderId".to_string(), Value::IntArray(fastnbt::IntArray::new(vec![1, -2, 3, 4]))),
            ("SpawnAngle".to_string(), Value::Float(0.5)),
            ("BorderSize".to_string(), Value::Double(59_999_968.0)),
        ]));
        let root_nbt = Value::Compound(HashMap::from([("Data".to_string(), data)]));
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&fastnbt::to_bytes(&root_nbt).unwrap()).unwrap();
        std::fs::write(w.join("level.dat"), gz.finish().unwrap()).unwrap();

        rename(&root, "w1", "  Yeni Ad ").unwrap();
        let world = &list(&root)[0];
        assert_eq!(world.name, "Yeni Ad");
        assert_eq!(world.seed.as_deref(), Some("-4172144997902289642"));
        assert!(w.join("level.dat_keykus").exists());

        let mut raw = Vec::new();
        GzDecoder::new(std::fs::read(w.join("level.dat")).unwrap().as_slice()).read_to_end(&mut raw).unwrap();
        let mut after: Value = fastnbt::from_bytes(&raw).unwrap();
        if let Value::Compound(top) = &mut after {
            if let Some(Value::Compound(d)) = top.get_mut("Data") {
                d.insert("LevelName".to_string(), Value::String("Eski".to_string()));
            }
        }
        assert_eq!(after, root_nbt);
        assert!(rename(&root, "w1", "   ").is_err());
        assert!(rename(&root, "../w1", "x").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn old_worlds_keep_their_seed_at_the_top() {
        let data = Value::Compound(HashMap::from([("RandomSeed".to_string(), Value::Long(42))]));
        let root = Value::Compound(HashMap::from([("Data".to_string(), data)]));
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        assert_eq!(parse_level(&gz.finish().unwrap()).unwrap().seed, Some(42));
    }

    #[test]
    fn garbage_level_dat_falls_back_to_folder_name() {
        let root = temp();
        let w = root.join("Benim Dünyam");
        std::fs::create_dir_all(&w).unwrap();
        std::fs::write(w.join("level.dat"), b"not gzip").unwrap();
        let worlds = list(&root);
        assert_eq!(worlds[0].name, "Benim Dünyam");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn backup_and_restore_round_trip() {
        let root = temp();
        let (saves, dir) = (root.join("saves"), root.join("backups"));
        make_world(&saves, "Dünya 1", "Kale");

        let b = backup(&saves, "Dünya 1", &dir).unwrap();
        let listed = list_backups(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].world, "Dünya 1");
        assert_eq!(listed[0].created, b.created);
        assert!(!listed[0].automatic);

        let folder = restore(&dir, &b.file, &saves).unwrap();
        assert_eq!(folder, "Dünya 1 (yedek 1)");
        assert_eq!(std::fs::read(saves.join(&folder).join("region/r.0.0.mca")).unwrap(), b"chunks");
        assert!(!saves.join(&folder).join("session.lock").exists());
        assert!(saves.join("Dünya 1").join("level.dat").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn auto_backup_only_runs_when_the_world_changed() {
        let root = temp();
        let (saves, dir) = (root.join("saves"), root.join("backups"));
        make_world(&saves, "W", "W");
        let first = auto_backup(&saves, &dir).unwrap().unwrap();
        assert!(first.automatic);
        assert_eq!(list_backups(&dir)[0].world, "W");
        assert!(auto_backup(&saves, &dir).unwrap().is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn automatic_backups_are_pruned_but_manual_ones_stay() {
        let root = temp();
        let (saves, dir) = (root.join("saves"), root.join("backups"));
        make_world(&saves, "W", "W");
        std::fs::create_dir_all(&dir).unwrap();
        for t in 1..=7 {
            std::fs::write(dir.join(format!("W__{t}__auto.zip")), b"z").unwrap();
        }
        std::fs::write(dir.join("W__3.zip"), b"z").unwrap();

        auto_backup(&saves, &dir).unwrap().unwrap();
        let left = list_backups(&dir);
        assert_eq!(left.iter().filter(|b| b.automatic).count(), AUTO_KEEP);
        assert_eq!(left.iter().filter(|b| !b.automatic).count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn zip_of(path: &Path, files: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, bytes) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn zipped_worlds_import_from_inside_a_folder_and_never_overwrite() {
        let root = temp();
        let (saves, file) = (root.join("saves"), root.join("indirilen.zip"));
        zip_of(&file, &[("dis/Kale/level.dat", b"l"), ("dis/Kale/region/r.mca", b"c"), ("dis/okuma.txt", b"x")]);
        assert_eq!(import_zip(&file, &saves).unwrap(), "Kale");
        assert_eq!(std::fs::read(saves.join("Kale/region/r.mca")).unwrap(), b"c");
        assert!(!saves.join("Kale/okuma.txt").exists());
        assert_eq!(import_zip(&file, &saves).unwrap(), "Kale (2)");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_zip_at_the_root_is_named_after_the_file_and_junk_is_refused() {
        let root = temp();
        let (saves, good, bad) = (root.join("saves"), root.join("Harita.zip"), root.join("bad.zip"));
        zip_of(&good, &[("level.dat", b"l")]);
        zip_of(&bad, &[("readme.txt", b"x")]);
        assert_eq!(import_zip(&good, &saves).unwrap(), "Harita");
        assert!(import_zip(&bad, &saves).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn copying_a_world_keeps_the_original_and_drops_the_lock() {
        let root = temp();
        let (a, b) = (root.join("a"), root.join("b"));
        make_world(&a, "W", "W");
        make_world(&b, "W", "Diger");
        assert_eq!(copy_to(&a, "W", &b).unwrap(), "W (2)");
        assert!(b.join("W (2)/region/r.0.0.mca").exists());
        assert!(!b.join("W (2)/session.lock").exists());
        assert!(a.join("W/level.dat").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn datapacks_are_validated_listed_and_removed() {
        let root = temp();
        let saves = root.join("saves");
        make_world(&saves, "W", "W");
        let (good, bad) = (root.join("pack.zip"), root.join("other.zip"));
        zip_of(&good, &[("pack.mcmeta", b"{}")]);
        zip_of(&bad, &[("x.txt", b"x")]);
        assert!(add_datapack(&saves, "W", &bad).is_err());
        add_datapack(&saves, "W", &good).unwrap();
        assert_eq!(list_datapacks(&saves, "W").unwrap()[0].file, "pack.zip");
        assert!(remove_datapack(&saves, "W", "../level.dat").is_err());
        remove_datapack(&saves, "W", "pack.zip").unwrap();
        assert!(list_datapacks(&saves, "W").unwrap().is_empty());
        assert!(saves.join("W/level.dat").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resolve_blocks_traversal() {
        let saves = Path::new("saves");
        assert!(resolve(saves, "Dünyam 1").is_ok());
        assert!(resolve(saves, "../mods").is_err());
        assert!(resolve(saves, "..").is_err());
        assert!(resolve(saves, "a\\b").is_err());
        assert!(backup_path(saves, "../x.zip").is_err());
    }
}
