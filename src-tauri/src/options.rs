//! The game's own settings files: `options.txt` for the quick settings, plus which
//! resource packs and shader pack the game will start with.

use anyhow::{bail, Result};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::mods;

/// Only these keys can be written from the launcher; everything else in the file is left alone.
pub const EDITABLE: [&str; 20] = [
    "renderDistance", "simulationDistance", "fov", "guiScale", "maxFps", "enableVsync", "graphicsMode",
    "particles", "gamma", "fullscreen", "entityShadows", "bobView", "soundCategory_master",
    "soundCategory_music", "autoJump", "toggleCrouch", "toggleSprint", "mouseSensitivity", "lang",
    "showSubtitles",
];

fn options_file(game_dir: &Path) -> PathBuf {
    game_dir.join("options.txt")
}

/// `key:value` lines, in file order. Lines without a colon are kept as they are.
fn parse(text: &str) -> Vec<(String, Option<String>)> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| match l.split_once(':') {
            Some((k, v)) => (k.to_string(), Some(v.to_string())),
            None => (l.to_string(), None),
        })
        .collect()
}

fn render(lines: &[(String, Option<String>)]) -> String {
    let mut out = String::new();
    for (k, v) in lines {
        match v {
            Some(v) => out.push_str(&format!("{k}:{v}\n")),
            None => out.push_str(&format!("{k}\n")),
        }
    }
    out
}

fn read_lines(game_dir: &Path) -> Vec<(String, Option<String>)> {
    std::fs::read_to_string(options_file(game_dir)).map(|t| parse(&t)).unwrap_or_default()
}

/// Sets keys in place, appending the ones the file doesn't have yet.
fn set_lines(lines: &mut Vec<(String, Option<String>)>, key: &str, value: &str) {
    match lines.iter_mut().find(|(k, _)| k == key) {
        Some(line) => line.1 = Some(value.to_string()),
        None => lines.push((key.to_string(), Some(value.to_string()))),
    }
}

fn write_lines(game_dir: &Path, lines: &[(String, Option<String>)]) -> Result<()> {
    std::fs::create_dir_all(game_dir)?;
    let file = options_file(game_dir);
    let tmp = file.with_extension("txt.tmp");
    std::fs::write(&tmp, render(lines))?;
    std::fs::rename(tmp, file)?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    pub exists: bool,
    pub values: BTreeMap<String, String>,
}

pub fn read(game_dir: &Path) -> Options {
    let lines = read_lines(game_dir);
    let values = lines
        .iter()
        .filter(|(k, _)| EDITABLE.contains(&k.as_str()))
        .filter_map(|(k, v)| Some((k.clone(), v.clone()?)))
        .collect();
    Options { exists: options_file(game_dir).exists(), values }
}

/// A value the game would accept for one of the editable keys: a number, a boolean or a language code.
fn valid_value(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

pub fn write(game_dir: &Path, changes: &BTreeMap<String, String>, language: &str) -> Result<()> {
    for (k, v) in changes {
        if !EDITABLE.contains(&k.as_str()) {
            bail!("{k} değiştirilemez");
        }
        if !valid_value(v) {
            bail!("{k} için geçersiz değer");
        }
    }
    let mut lines = read_lines(game_dir);
    if lines.is_empty() {
        // Same first-run defaults the launcher writes before the first start.
        if !language.is_empty() {
            set_lines(&mut lines, "lang", language);
        }
        set_lines(&mut lines, "onboardAccessibility", "false");
    }
    for (k, v) in changes {
        set_lines(&mut lines, k, v);
    }
    write_lines(game_dir, &lines)
}

// ---- Resource packs --------------------------------------------------------

fn pack_list(lines: &[(String, Option<String>)], key: &str) -> Vec<String> {
    lines
        .iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| serde_json::from_str::<Vec<String>>(v.as_deref()?).ok())
        .unwrap_or_default()
}

/// Packs the game will load, as their file names in `resourcepacks`.
pub fn active_resource_packs(game_dir: &Path) -> Vec<String> {
    pack_list(&read_lines(game_dir), "resourcePacks")
        .into_iter()
        .filter_map(|p| p.strip_prefix("file/").map(str::to_string))
        .collect()
}

/// Turns a pack on (on top of the others, so it wins) or off for the next start.
pub fn set_resource_pack(game_dir: &Path, file: &str, on: bool, language: &str) -> Result<()> {
    mods::safe_child(&game_dir.join("resourcepacks"), file)?;
    let entry = format!("file/{file}");
    let mut lines = read_lines(game_dir);
    let mut packs = pack_list(&lines, "resourcePacks");
    if packs.is_empty() {
        packs.push("vanilla".to_string());
    }
    packs.retain(|p| p != &entry);
    if on {
        packs.push(entry.clone());
    }
    // A pack the game once flagged as made for another version stays off unless it's taken out of this list.
    let mut incompatible = pack_list(&lines, "incompatibleResourcePacks");
    incompatible.retain(|p| p != &entry);
    if lines.is_empty() {
        if !language.is_empty() {
            set_lines(&mut lines, "lang", language);
        }
        set_lines(&mut lines, "onboardAccessibility", "false");
    }
    set_lines(&mut lines, "resourcePacks", &serde_json::to_string(&packs)?);
    if lines.iter().any(|(k, _)| k == "incompatibleResourcePacks") {
        set_lines(&mut lines, "incompatibleResourcePacks", &serde_json::to_string(&incompatible)?);
    }
    write_lines(game_dir, &lines)
}

// ---- Shader packs ----------------------------------------------------------

/// The mod that will load shaders, and where it keeps its choice.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum ShaderLoader {
    Iris,
    Oculus,
    Optifine,
}

impl ShaderLoader {
    fn settings_file(self, game_dir: &Path) -> PathBuf {
        match self {
            Self::Iris => game_dir.join("config").join("iris.properties"),
            Self::Oculus => game_dir.join("config").join("oculus.properties"),
            Self::Optifine => game_dir.join("optionsshaders.txt"),
        }
    }
}

pub fn shader_loader(game_dir: &Path) -> Option<ShaderLoader> {
    let jars = mods::enabled_jars(&game_dir.join("mods"));
    let has = |id: &str| jars.iter().any(|(_, info)| info.metas.iter().any(|m| m.id == id));
    if has("iris") {
        return Some(ShaderLoader::Iris);
    }
    if has("oculus") {
        return Some(ShaderLoader::Oculus);
    }
    // OptiFine has no mod metadata of its own; its jar name is the only sign of it.
    jars.iter()
        .any(|(file, _)| file.to_lowercase().contains("optifine"))
        .then_some(ShaderLoader::Optifine)
}

/// Java `.properties` values: backslashes and anything outside ASCII are escaped, which every reader accepts.
fn escape_property(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

fn unescape_property(value: &str) -> String {
    let mut units: Vec<u16> = Vec::new();
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u16; 2];
            units.extend_from_slice(c.encode_utf16(&mut buf));
            continue;
        }
        match chars.next() {
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Ok(n) = u16::from_str_radix(&hex, 16) {
                    units.push(n);
                }
            }
            Some('t') => units.push(9),
            Some('n') => units.push(10),
            Some('r') => units.push(13),
            Some(other) => {
                let mut buf = [0u16; 2];
                units.extend_from_slice(other.encode_utf16(&mut buf));
            }
            None => {}
        }
    }
    String::from_utf16_lossy(&units)
}

/// `key=value` lines as a reader of `.properties` / `optionsshaders.txt` would see them.
fn read_properties(file: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim_start().starts_with('#') && !l.trim_start().starts_with('!'))
        .filter_map(|l| {
            let at = l.find(['=', ':'])?;
            Some((l[..at].trim().to_string(), unescape_property(l[at + 1..].trim_start())))
        })
        .collect()
}

fn write_properties(file: &Path, changes: &[(&str, String)], escape: bool) -> Result<()> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for (key, value) in changes {
        let value = if escape { escape_property(value) } else { value.clone() };
        let line = format!("{key}={value}");
        let at = lines.iter().position(|l| {
            let l = l.trim_start();
            l.split(['=', ':']).next().map(str::trim) == Some(*key)
        });
        match at {
            Some(i) => lines[i] = line,
            None => lines.push(line),
        }
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, lines.join("\n") + "\n")?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderState {
    pub loader: Option<ShaderLoader>,
    /// The pack the game will start with, if shaders are on.
    pub active: Option<String>,
}

pub fn shader_state(game_dir: &Path) -> ShaderState {
    let Some(loader) = shader_loader(game_dir) else {
        return ShaderState { loader: None, active: None };
    };
    let props = read_properties(&loader.settings_file(game_dir));
    let get = |k: &str| props.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
    let pack = get("shaderPack").filter(|p| !p.is_empty() && p != "OFF" && p != "(internal)");
    let on = match loader {
        ShaderLoader::Optifine => true,
        _ => get("enableShaders").is_none_or(|v| v == "true"),
    };
    ShaderState { loader: Some(loader), active: pack.filter(|_| on) }
}

/// Makes `file` the shader pack the game starts with, or turns shaders off when `file` is `None`.
pub fn set_shader(game_dir: &Path, file: Option<&str>) -> Result<()> {
    let Some(loader) = shader_loader(game_dir) else {
        bail!("Shader kullanmak için önce Iris ya da OptiFine kurulmalı");
    };
    if let Some(f) = file {
        mods::safe_child(&game_dir.join("shaderpacks"), f)?;
    }
    let target = loader.settings_file(game_dir);
    match (loader, file) {
        (ShaderLoader::Optifine, Some(f)) => write_properties(&target, &[("shaderPack", f.to_string())], false),
        (ShaderLoader::Optifine, None) => write_properties(&target, &[("shaderPack", "OFF".to_string())], false),
        (_, Some(f)) => write_properties(&target, &[("shaderPack", f.to_string()), ("enableShaders", "true".to_string())], true),
        (_, None) => write_properties(&target, &[("enableShaders", "false".to_string())], true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keykus-opt-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn changes_keep_every_other_line_in_place() {
        let dir = temp();
        std::fs::write(dir.join("options.txt"), "version:3955\nfov:0.0\nkey_key.jump:key.keyboard.space\nrenderDistance:12\n").unwrap();
        let changes = BTreeMap::from([("renderDistance".to_string(), "20".to_string()), ("gamma".to_string(), "1.0".to_string())]);
        write(&dir, &changes, "tr_tr").unwrap();
        let text = std::fs::read_to_string(dir.join("options.txt")).unwrap();
        assert_eq!(text, "version:3955\nfov:0.0\nkey_key.jump:key.keyboard.space\nrenderDistance:20\ngamma:1.0\n");
        assert_eq!(read(&dir).values["renderDistance"], "20");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unknown_keys_and_odd_values_are_refused() {
        let dir = temp();
        assert!(write(&dir, &BTreeMap::from([("key_key.jump".to_string(), "x".to_string())]), "").is_err());
        assert!(write(&dir, &BTreeMap::from([("lang".to_string(), "tr\nfov:9".to_string())]), "").is_err());
        assert!(!dir.join("options.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_first_write_starts_from_the_launchers_defaults() {
        let dir = temp();
        write(&dir, &BTreeMap::from([("fov".to_string(), "0.25".to_string())]), "tr_tr").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("options.txt")).unwrap(), "lang:tr_tr\nonboardAccessibility:false\nfov:0.25\n");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn resource_packs_go_on_top_and_come_off_cleanly() {
        let dir = temp();
        std::fs::create_dir_all(dir.join("resourcepacks")).unwrap();
        std::fs::write(dir.join("options.txt"), "resourcePacks:[\"vanilla\",\"fabric\",\"file/Old.zip\"]\nincompatibleResourcePacks:[\"file/New Pack.zip\"]\n").unwrap();
        set_resource_pack(&dir, "New Pack.zip", true, "").unwrap();
        assert_eq!(active_resource_packs(&dir), vec!["Old.zip", "New Pack.zip"]);
        let text = std::fs::read_to_string(dir.join("options.txt")).unwrap();
        assert!(text.contains("incompatibleResourcePacks:[]"));
        set_resource_pack(&dir, "Old.zip", false, "").unwrap();
        assert_eq!(active_resource_packs(&dir), vec!["New Pack.zip"]);
        assert!(set_resource_pack(&dir, "../x.zip", true, "").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn properties_round_trip_names_with_any_letters() {
        let name = "Bliss Şader v2 (ç).zip";
        assert_eq!(unescape_property(&escape_property(name)), name);
        assert!(escape_property(name).is_ascii());
        assert_eq!(unescape_property("a\\:b\\\\c"), "a:b\\c");
    }

    #[test]
    fn iris_choice_is_written_where_iris_reads_it() {
        let dir = temp();
        std::fs::create_dir_all(dir.join("config")).unwrap();
        std::fs::write(dir.join("config").join("iris.properties"), "#Iris\nmaxShadowRenderDistance=32\nenableShaders=false\n").unwrap();
        let file = ShaderLoader::Iris.settings_file(&dir);
        write_properties(&file, &[("shaderPack", "Complementary Ü.zip".to_string()), ("enableShaders", "true".to_string())], true).unwrap();
        let props = read_properties(&file);
        assert!(props.contains(&("shaderPack".to_string(), "Complementary Ü.zip".to_string())));
        assert!(props.contains(&("enableShaders".to_string(), "true".to_string())));
        assert!(props.contains(&("maxShadowRenderDistance".to_string(), "32".to_string())));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
