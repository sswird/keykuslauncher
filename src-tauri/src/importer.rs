//! Finds profiles left behind by other launchers and copies them in.

use crate::store::Loader;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub launcher: String,
    pub name: String,
    pub path: String,
    pub game: String,
    pub loader: Loader,
    pub loader_version: Option<String>,
    /// The official folder also holds the game itself, which isn't worth copying.
    pub selective: bool,
}

/// Parses the installed-version ids that launchers write, e.g. `1.20.1-forge-47.2.0`.
fn parse_version_id(id: &str) -> (String, Loader, Option<String>) {
    if let Some(rest) = id.strip_prefix("fabric-loader-") {
        if let Some((loader, game)) = rest.split_once('-') {
            return (game.to_string(), Loader::Fabric, Some(loader.to_string()));
        }
    }
    if let Some(rest) = id.strip_prefix("quilt-loader-") {
        if let Some((loader, game)) = rest.split_once('-') {
            return (game.to_string(), Loader::Quilt, Some(loader.to_string()));
        }
    }
    if let Some(version) = id.strip_prefix("neoforge-") {
        let parts: Vec<&str> = version.split('.').collect();
        // `21.1.77` belongs to game 1.21.1, `26.3.0.101` to game 26.3.
        let game = match parts.as_slice() {
            [major, minor, _] if *minor == "0" => format!("1.{major}"),
            [major, minor, _] => format!("1.{major}.{minor}"),
            [major, minor, "0", _] => format!("{major}.{minor}"),
            [major, minor, patch, _] => format!("{major}.{minor}.{patch}"),
            _ => String::new(),
        };
        return (game, Loader::NeoForge, Some(version.to_string()));
    }
    if let Some((game, forge)) = id.split_once("-forge-") {
        return (game.to_string(), Loader::Forge, Some(forge.to_string()));
    }
    (id.to_string(), Loader::Vanilla, None)
}

fn official_profile(root: &Path) -> Option<Found> {
    if !root.join("saves").exists() && !root.join("options.txt").exists() {
        return None;
    }
    let profiles: Value = std::fs::read(root.join("launcher_profiles.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null);
    let last = profiles["profiles"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.values())
        .max_by_key(|p| p["lastUsed"].as_str().unwrap_or("").to_string())
        .and_then(|p| p["lastVersionId"].as_str())
        .unwrap_or("latest-release");
    let (game, loader, loader_version) = match last {
        "latest-release" | "latest-snapshot" => (String::new(), Loader::Vanilla, None),
        id => parse_version_id(id),
    };
    Some(Found {
        launcher: "Resmi Launcher".to_string(),
        name: "Resmi Launcher".to_string(),
        path: root.to_string_lossy().into_owned(),
        game,
        loader,
        loader_version,
        selective: true,
    })
}

fn prism_instances(root: &Path, label: &str, out: &mut Vec<Found>) {
    for entry in std::fs::read_dir(root.join("instances")).into_iter().flatten().flatten() {
        let dir = entry.path();
        let Some(pack) = std::fs::read(dir.join("mmc-pack.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
            continue;
        };
        let component = |uid: &str| {
            pack["components"].as_array().into_iter().flatten()
                .find(|c| c["uid"] == uid)
                .and_then(|c| c["version"].as_str().or(c["cachedVersion"].as_str()))
                .map(str::to_string)
        };
        let Some(game) = component("net.minecraft") else { continue };
        let (loader, loader_version) = if let Some(v) = component("net.fabricmc.fabric-loader") {
            (Loader::Fabric, Some(v))
        } else if let Some(v) = component("org.quiltmc.quilt-loader") {
            (Loader::Quilt, Some(v))
        } else if let Some(v) = component("net.neoforged") {
            (Loader::NeoForge, Some(v))
        } else if let Some(v) = component("net.minecraftforge") {
            (Loader::Forge, Some(v))
        } else {
            (Loader::Vanilla, None)
        };
        let Some(game_dir) = [".minecraft", "minecraft"].iter().map(|d| dir.join(d)).find(|d| d.exists()) else {
            continue;
        };
        let name = std::fs::read_to_string(dir.join("instance.cfg"))
            .ok()
            .and_then(|cfg| cfg.lines().find_map(|l| l.strip_prefix("name=").map(str::to_string)))
            .unwrap_or_else(|| entry.file_name().to_string_lossy().into_owned());
        out.push(Found {
            launcher: label.to_string(),
            name,
            path: game_dir.to_string_lossy().into_owned(),
            game,
            loader,
            loader_version,
            selective: false,
        });
    }
}

fn curseforge_instances(root: &Path, out: &mut Vec<Found>) {
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let dir = entry.path();
        let Some(info) = std::fs::read(dir.join("minecraftinstance.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
            continue;
        };
        let game = info["gameVersion"].as_str().unwrap_or("").to_string();
        if game.is_empty() {
            continue;
        }
        let loader_id = info["baseModLoader"]["name"].as_str().unwrap_or("");
        let (loader, loader_version) = match loader_id.split_once('-') {
            Some(("forge", v)) => (Loader::Forge, Some(v.to_string())),
            Some(("neoforge", v)) => (Loader::NeoForge, Some(v.to_string())),
            // Fabric ids carry the game version as a suffix: `fabric-0.15.7-1.20.1`.
            Some(("fabric", v)) => (Loader::Fabric, Some(v.split('-').next().unwrap_or(v).to_string())),
            Some(("quilt", v)) => (Loader::Quilt, Some(v.split('-').next().unwrap_or(v).to_string())),
            _ => (Loader::Vanilla, None),
        };
        out.push(Found {
            launcher: "CurseForge".to_string(),
            name: info["name"].as_str().map(str::to_string).unwrap_or_else(|| entry.file_name().to_string_lossy().into_owned()),
            path: dir.to_string_lossy().into_owned(),
            game,
            loader,
            loader_version,
            selective: false,
        });
    }
}

pub fn scan() -> Vec<Found> {
    let mut out = Vec::new();
    if let Some(appdata) = dirs::config_dir() {
        out.extend(official_profile(&appdata.join(".minecraft")));
        prism_instances(&appdata.join("PrismLauncher"), "Prism Launcher", &mut out);
        prism_instances(&appdata.join("PolyMC"), "PolyMC", &mut out);
    }
    if let Some(home) = dirs::home_dir() {
        curseforge_instances(&home.join("curseforge").join("minecraft").join("Instances"), &mut out);
    }
    out
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

const SELECTIVE_DIRS: [&str; 6] = ["saves", "mods", "resourcepacks", "shaderpacks", "screenshots", "config"];
const SELECTIVE_FILES: [&str; 3] = ["options.txt", "optionsof.txt", "servers.dat"];
/// Caches and logs that would only waste space in the copy.
const SKIP_DIRS: [&str; 4] = ["logs", "crash-reports", ".cache", "webcache2"];

pub fn import(found: &Found, target: &Path) -> Result<()> {
    let source = PathBuf::from(&found.path);
    std::fs::create_dir_all(target)?;
    if found.selective {
        for dir in SELECTIVE_DIRS {
            if source.join(dir).exists() {
                copy_tree(&source.join(dir), &target.join(dir))?;
            }
        }
        for file in SELECTIVE_FILES {
            if source.join(file).exists() {
                std::fs::copy(source.join(file), target.join(file))?;
            }
        }
        return Ok(());
    }
    for entry in std::fs::read_dir(&source)?.flatten() {
        let name = entry.file_name();
        let to = target.join(&name);
        if entry.file_type()?.is_dir() {
            if !SKIP_DIRS.iter().any(|s| name == *s) {
                copy_tree(&entry.path(), &to)?;
            }
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keykus-import-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn version_ids() {
        assert_eq!(parse_version_id("1.21.1"), ("1.21.1".to_string(), Loader::Vanilla, None));
        assert_eq!(parse_version_id("fabric-loader-0.16.5-1.21.1"), ("1.21.1".to_string(), Loader::Fabric, Some("0.16.5".to_string())));
        assert_eq!(parse_version_id("1.20.1-forge-47.2.0"), ("1.20.1".to_string(), Loader::Forge, Some("47.2.0".to_string())));
        assert_eq!(parse_version_id("neoforge-21.1.77"), ("1.21.1".to_string(), Loader::NeoForge, Some("21.1.77".to_string())));
        assert_eq!(parse_version_id("neoforge-21.0.10"), ("1.21".to_string(), Loader::NeoForge, Some("21.0.10".to_string())));
        assert_eq!(parse_version_id("neoforge-26.3.0.101"), ("26.3".to_string(), Loader::NeoForge, Some("26.3.0.101".to_string())));
    }

    #[test]
    fn prism_instance_is_detected() {
        let root = temp();
        let inst = root.join("instances").join("MyPack");
        std::fs::create_dir_all(inst.join(".minecraft").join("mods")).unwrap();
        std::fs::write(inst.join("instance.cfg"), "[General]\nname=Benim Paketim\n").unwrap();
        std::fs::write(inst.join("mmc-pack.json"), r#"{"components":[{"uid":"net.minecraft","version":"1.20.1"},{"uid":"net.fabricmc.fabric-loader","version":"0.15.7"}]}"#).unwrap();
        let mut found = Vec::new();
        prism_instances(&root, "Prism Launcher", &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Benim Paketim");
        assert_eq!(found[0].game, "1.20.1");
        assert_eq!(found[0].loader, Loader::Fabric);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn curseforge_instance_is_detected() {
        let root = temp();
        let inst = root.join("Pack A");
        std::fs::create_dir_all(&inst).unwrap();
        std::fs::write(inst.join("minecraftinstance.json"), r#"{"name":"Pack A","gameVersion":"1.20.1","baseModLoader":{"name":"fabric-0.15.7-1.20.1"}}"#).unwrap();
        let mut found = Vec::new();
        curseforge_instances(&root, &mut found);
        assert_eq!(found[0].loader_version.as_deref(), Some("0.15.7"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn official_import_copies_only_player_data() {
        let root = temp();
        let source = root.join(".minecraft");
        std::fs::create_dir_all(source.join("saves").join("W")).unwrap();
        std::fs::create_dir_all(source.join("versions").join("1.21")).unwrap();
        std::fs::write(source.join("saves").join("W").join("level.dat"), b"x").unwrap();
        std::fs::write(source.join("versions").join("1.21").join("big.jar"), b"x").unwrap();
        std::fs::write(source.join("options.txt"), b"o").unwrap();
        let found = official_profile(&source).unwrap();
        assert!(found.selective);

        let target = root.join("t");
        import(&found, &target).unwrap();
        assert!(target.join("saves/W/level.dat").exists());
        assert!(target.join("options.txt").exists());
        assert!(!target.join("versions").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
