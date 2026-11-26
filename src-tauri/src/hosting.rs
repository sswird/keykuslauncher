//! Servers hosted on this PC: installing each kind, their settings files, players, worlds and console lines.
//! Nothing here starts a server; `hostcmd` does that.

use crate::forge;
use crate::game;
use crate::net::{stage, Download, Net, Report};
use crate::paths::Paths;
use crate::store::{Hosted, Loader, ServerKind};
use crate::worlds;
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, UNIX_EPOCH};

const PAPER_API: &str = "https://fill.papermc.io/v3/projects/paper";
const PURPUR_API: &str = "https://api.purpurmc.org/v2/purpur";
const FABRIC_META: &str = "https://meta.fabricmc.net/v2";
const QUILT_META: &str = "https://meta.quiltmc.org/v3";
const MODRINTH: &str = "https://api.modrinth.com/v2";
const MOJANG_PROFILE: &str = "https://api.mojang.com/users/profiles/minecraft";
pub const DEFAULT_PORT: u16 = 25565;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Scratch space for installers, inside the server's folder so moves stay on one drive.
const INSTALL_DIR: &str = ".keykus-install";
pub const BACKUP_DIR: &str = "backups";

// ---- Kinds -----------------------------------------------------------------

pub fn label(kind: ServerKind) -> &'static str {
    match kind {
        ServerKind::Vanilla => "Vanilla",
        ServerKind::Paper => "Paper",
        ServerKind::Purpur => "Purpur",
        ServerKind::Fabric => "Fabric",
        ServerKind::Quilt => "Quilt",
        ServerKind::Forge => "Forge",
        ServerKind::NeoForge => "NeoForge",
    }
}

/// The client loader whose mods this server runs; Paper and Purpur take plugins instead.
pub fn loader(kind: ServerKind) -> Option<Loader> {
    match kind {
        ServerKind::Fabric => Some(Loader::Fabric),
        ServerKind::Quilt => Some(Loader::Quilt),
        ServerKind::Forge => Some(Loader::Forge),
        ServerKind::NeoForge => Some(Loader::NeoForge),
        _ => None,
    }
}

pub fn for_loader(loader: Loader) -> ServerKind {
    match loader {
        Loader::Vanilla => ServerKind::Vanilla,
        Loader::Fabric => ServerKind::Fabric,
        Loader::Quilt => ServerKind::Quilt,
        Loader::Forge => ServerKind::Forge,
        Loader::NeoForge => ServerKind::NeoForge,
    }
}

pub fn takes_plugins(kind: ServerKind) -> bool {
    matches!(kind, ServerKind::Paper | ServerKind::Purpur)
}

/// Where its mods or plugins go; a vanilla server has neither.
pub fn content_dir(dir: &Path, kind: ServerKind) -> Option<PathBuf> {
    if takes_plugins(kind) {
        Some(dir.join("plugins"))
    } else {
        loader(kind).map(|_| dir.join("mods"))
    }
}

/// `1.21.4` -> [1, 21, 4]; anything after a dash (pre-releases) is ignored.
fn version_key(v: &str) -> Vec<u32> {
    v.split('-').next().unwrap_or(v).split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Whether `a` is a later game version than `b`.
pub fn newer(a: &str, b: &str) -> bool {
    version_key(a) > version_key(b)
}

/// Whether a game version is at least `major.minor`. Snapshots and unknown names count as new.
pub fn at_least(version: &str, major: u32, minor: u32) -> bool {
    let key = version_key(version);
    match (key.first(), key.get(1)) {
        (Some(&a), Some(&b)) if a > 0 => (a, b) >= (major, minor),
        _ => true,
    }
}

/// Game versions a platform builds for, newest first. Empty means every release Mojang has.
pub async fn versions(net: &Net, kind: ServerKind) -> Result<Vec<String>> {
    let mut list: Vec<String> = match kind {
        ServerKind::Paper => {
            let res: Value = net.json(PAPER_API).await.context("Paper sürümleri alınamadı")?;
            res["versions"].as_object().into_iter().flatten()
                .flat_map(|(_, list)| list.as_array().cloned().unwrap_or_default())
                .filter_map(|v| v.as_str().filter(|v| !v.contains('-')).map(str::to_string))
                .collect()
        }
        ServerKind::Purpur => {
            let res: Value = net.json(PURPUR_API).await.context("Purpur sürümleri alınamadı")?;
            res["versions"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect()
        }
        _ => return Ok(Vec::new()),
    };
    list.sort_by_key(|v| std::cmp::Reverse(version_key(v)));
    list.dedup();
    Ok(list)
}

pub async fn loader_versions(net: &Net, kind: ServerKind, game: &str) -> Result<Vec<String>> {
    match loader(kind) {
        Some(l) => game::loader_versions(net, l, game).await,
        None => Ok(Vec::new()),
    }
}

// ---- server.properties -----------------------------------------------------

/// Undoes Java's properties escaping: `\:`, `\=`, `\n`, `\uXXXX` and friends.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('f') => out.push('\x0c'),
            Some('u') => {
                let hex: String = it.by_ref().take(4).collect();
                if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// Java's escaping, writing everything outside printable ASCII as `\uXXXX`
/// so the file reads the same whichever encoding the server version assumes.
fn escape(s: &str, is_key: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x0c' => out.push_str("\\f"),
            '=' | ':' | '#' | '!' => {
                out.push('\\');
                out.push(c);
            }
            ' ' if is_key || i == 0 => out.push_str("\\ "),
            c if !(' '..='~').contains(&c) => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04X}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// The key and value on one line, unless it's blank or a comment.
fn parse_line(line: &str) -> Option<(String, String)> {
    let t = line.trim_start_matches([' ', '\t', '\x0c']);
    if t.is_empty() || t.starts_with('#') || t.starts_with('!') {
        return None;
    }
    let chars: Vec<char> = t.chars().collect();
    let mut i = 0;
    let mut key = String::new();
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            key.push(c);
            key.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '=' || c == ':' || c == ' ' || c == '\t' || c == '\x0c' {
            break;
        }
        key.push(c);
        i += 1;
    }
    while i < chars.len() && matches!(chars[i], ' ' | '\t' | '\x0c') {
        i += 1;
    }
    if i < chars.len() && (chars[i] == '=' || chars[i] == ':') {
        i += 1;
        while i < chars.len() && matches!(chars[i], ' ' | '\t' | '\x0c') {
            i += 1;
        }
    }
    let value: String = chars[i..].iter().collect();
    Some((unescape(&key), unescape(&value)))
}

/// Newer servers write UTF-8; older ones ISO-8859-1.
fn read_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().iter().map(|&b| b as char).collect()))
}

pub fn read_properties(dir: &Path) -> BTreeMap<String, String> {
    read_text(&dir.join("server.properties"))
        .unwrap_or_default()
        .lines()
        .filter_map(parse_line)
        .collect()
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Changes only the given keys; comments, order and every other line stay as they were.
pub fn write_properties(dir: &Path, changes: &BTreeMap<String, String>) -> Result<()> {
    let path = dir.join("server.properties");
    let text = read_text(&path).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if lines.is_empty() {
        lines.push("#Minecraft server properties".to_string());
    }
    let mut pending = changes.clone();
    for line in lines.iter_mut() {
        if let Some((key, _)) = parse_line(line) {
            if let Some(value) = pending.remove(&key) {
                *line = format!("{}={}", escape(&key, true), escape(&value, false));
            }
        }
    }
    for (key, value) in pending {
        lines.push(format!("{}={}", escape(&key, true), escape(&value, false)));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    write_atomic(&path, out.as_bytes())
}

const MODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];
const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];
const LEVEL_TYPES: [&str; 4] = ["normal", "flat", "large_biomes", "amplified"];

/// Checks a value the launcher lets people change and writes it the way this version reads it.
pub fn check_property(key: &str, value: &str, version: &str) -> Result<String> {
    let v = value.trim();
    let number = |lo: i64, hi: i64| -> Result<String> {
        let n: i64 = v.parse().map_err(|_| anyhow!("{key} bir sayı olmalı"))?;
        if !(lo..=hi).contains(&n) {
            bail!("{key} {lo} ile {hi} arasında olmalı");
        }
        Ok(n.to_string())
    };
    let pick = |options: &[&str]| -> Result<usize> {
        options.iter().position(|o| *o == v).ok_or_else(|| anyhow!("{key} için geçersiz değer"))
    };
    // Before 1.14 the server read game mode and difficulty as numbers.
    let named = at_least(version, 1, 14);
    match key {
        "motd" => {
            let text = value.replace('\r', "");
            if text.chars().count() > 160 || text.matches('\n').count() > 1 {
                bail!("Açıklama en fazla iki satır ve 160 karakter olabilir");
            }
            Ok(text)
        }
        "server-port" => number(1, 65535),
        "max-players" => number(1, 10_000),
        "view-distance" | "simulation-distance" => number(2, 32),
        "spawn-protection" => number(0, 10_000),
        "gamemode" => pick(&MODES).map(|i| if named { MODES[i].to_string() } else { i.to_string() }),
        "difficulty" => pick(&DIFFICULTIES).map(|i| if named { DIFFICULTIES[i].to_string() } else { i.to_string() }),
        "level-type" => pick(&LEVEL_TYPES).map(|i| {
            if at_least(version, 1, 19) {
                format!("minecraft:{}", LEVEL_TYPES[i])
            } else {
                ["default", "flat", "largebiomes", "amplified"][i].to_string()
            }
        }),
        "level-seed" => {
            if v.chars().count() > 64 || v.contains(['\n', '\r']) {
                bail!("Seed en fazla 64 karakter olabilir");
            }
            Ok(v.to_string())
        }
        "hardcore" | "pvp" | "online-mode" | "white-list" | "enforce-whitelist" | "allow-flight" | "allow-nether"
        | "enable-command-block" | "generate-structures" | "spawn-monsters" | "hide-online-players" => match v {
            "true" | "false" => Ok(v.to_string()),
            _ => bail!("{key} açık ya da kapalı olmalı"),
        },
        _ => bail!("{key} buradan değiştirilemez"),
    }
}

/// The reverse of `check_property`: old numeric and namespaced values as the names the page uses.
pub fn normalize_property(key: &str, value: &str) -> String {
    let v = value.trim();
    let by_number = |names: &[&str; 4]| v.parse::<usize>().ok().and_then(|i| names.get(i)).map_or(v.to_string(), |n| n.to_string());
    match key {
        "gamemode" => by_number(&MODES),
        "difficulty" => by_number(&DIFFICULTIES),
        "level-type" => match v.trim_start_matches("minecraft:").to_ascii_lowercase().as_str() {
            "default" | "normal" | "" => "normal".to_string(),
            "largebiomes" | "large_biomes" => "large_biomes".to_string(),
            other => other.to_string(),
        },
        _ => value.to_string(),
    }
}

pub fn port_of(dir: &Path) -> u16 {
    read_properties(dir).get("server-port").and_then(|p| p.trim().parse().ok()).unwrap_or(DEFAULT_PORT)
}

/// Something answers on this port on this PC. A connect needs no listening socket of our own,
/// so it never makes Windows ask about the firewall.
pub fn port_busy(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(250)).is_ok()
}

/// The first port from 25565 up that no other hosted server uses and nothing answers on.
pub fn free_port(taken: &[u16]) -> u16 {
    (DEFAULT_PORT..DEFAULT_PORT + 200).find(|p| !taken.contains(p) && !port_busy(*p)).unwrap_or(DEFAULT_PORT)
}

// ---- EULA ------------------------------------------------------------------

pub fn eula_accepted(dir: &Path) -> bool {
    read_text(&dir.join("eula.txt")).is_some_and(|t| t.lines().any(|l| l.trim().eq_ignore_ascii_case("eula=true")))
}

/// Only ever called from the player's own click on the EULA box.
pub fn accept_eula(dir: &Path) -> Result<()> {
    write_atomic(
        &dir.join("eula.txt"),
        b"#By changing the setting below to TRUE you are indicating your agreement to our EULA (https://aka.ms/MinecraftEULA).\n#Accepted by the player in Keykus Launcher.\neula=true\n",
    )
}

// ---- Players ---------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum List {
    Ops,
    Whitelist,
    Banned,
}

impl List {
    fn file(self) -> &'static str {
        match self {
            List::Ops => "ops.json",
            List::Whitelist => "whitelist.json",
            List::Banned => "banned-players.json",
        }
    }

    /// The console command that does the same on a running server.
    pub fn command(self, add: bool, name: &str) -> String {
        let verb = match (self, add) {
            (List::Ops, true) => "op",
            (List::Ops, false) => "deop",
            (List::Whitelist, true) => "whitelist add",
            (List::Whitelist, false) => "whitelist remove",
            (List::Banned, true) => "ban",
            (List::Banned, false) => "pardon",
        };
        format!("{verb} {name}")
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub name: String,
    pub uuid: String,
    pub reason: String,
}

/// A Java Edition name, or a Bedrock one behind Floodgate's dot prefix.
pub fn valid_player(name: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.?[A-Za-z0-9_]{1,16}$").unwrap());
    RE.is_match(name)
}

fn read_entries(path: &Path) -> Vec<Value> {
    read_text(path).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn people(dir: &Path, list: List) -> Vec<Person> {
    read_entries(&dir.join(list.file()))
        .iter()
        .filter_map(|e| {
            Some(Person {
                name: e["name"].as_str()?.to_string(),
                uuid: e["uuid"].as_str().unwrap_or("").to_string(),
                reason: e["reason"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// For a stopped server; a running one owns these files and is changed through its console.
pub fn add_person(dir: &Path, list: List, name: &str, uuid: &str, now: u64) -> Result<()> {
    let path = dir.join(list.file());
    let mut entries = read_entries(&path);
    entries.retain(|e| !e["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)));
    entries.push(match list {
        List::Ops => serde_json::json!({ "uuid": uuid, "name": name, "level": 4, "bypassesPlayerLimit": false }),
        List::Whitelist => serde_json::json!({ "uuid": uuid, "name": name }),
        List::Banned => serde_json::json!({
            "uuid": uuid, "name": name, "created": ban_time(now), "source": "Keykus Launcher", "expires": "forever", "reason": "Yasaklandı",
        }),
    });
    write_atomic(&path, &serde_json::to_vec_pretty(&entries)?)
}

pub fn remove_person(dir: &Path, list: List, name: &str) -> Result<bool> {
    let path = dir.join(list.file());
    let mut entries = read_entries(&path);
    let before = entries.len();
    entries.retain(|e| !e["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)));
    if entries.len() == before {
        return Ok(false);
    }
    write_atomic(&path, &serde_json::to_vec_pretty(&entries)?)?;
    Ok(true)
}

pub fn dashed(uuid: &str) -> String {
    let u: String = uuid.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_lowercase();
    if u.len() != 32 {
        return uuid.to_string();
    }
    format!("{}-{}-{}-{}-{}", &u[..8], &u[8..12], &u[12..16], &u[16..20], &u[20..])
}

/// A real account's id, which online-mode servers key their lists by.
pub async fn account_uuid(net: &Net, name: &str) -> Result<(String, String)> {
    let found: Value = net
        .json(&format!("{MOJANG_PROFILE}/{}", urlencoding::encode(name)))
        .await
        .map_err(|_| anyhow!("{name} adında bir Minecraft hesabı bulunamadı (ya da internet yok)"))?;
    let id = found["id"].as_str().ok_or_else(|| anyhow!("{name} bulunamadı"))?;
    let real = found["name"].as_str().unwrap_or(name);
    Ok((real.to_string(), dashed(id)))
}

/// `2026-11-15 12:00:00 +0000`, the format the server writes ban dates in.
fn ban_time(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} +0000", rem / 3600, rem % 3600 / 60, rem % 60)
}

// ---- Console lines ---------------------------------------------------------

#[derive(Debug, PartialEq)]
pub enum LogEvent {
    Ready,
    Stopping,
    Joined(String),
    Left(String),
    Online(Vec<String>),
    PortTaken,
    NeedsEula,
}

/// What a console line means for the server's state. Only the logger's own prefix is trusted,
/// so a player can't fake a join by typing one into chat.
pub fn log_event(line: &str) -> Option<LogEvent> {
    static JOIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\.?[A-Za-z0-9_]{1,16}) joined the game$").unwrap());
    static LEFT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\.?[A-Za-z0-9_]{1,16}) left the game$").unwrap());
    static READY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Done \([^)]*\)! For help").unwrap());
    static LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^There are \d+ of a max of \d+ players online:\s*(.*)$").unwrap());
    let line = line.trim_end();
    if line.contains("FAILED TO BIND TO PORT") {
        return Some(LogEvent::PortTaken);
    }
    let (prefix, message) = line.split_once("]: ")?;
    if !prefix.starts_with('[') {
        return None;
    }
    if READY.is_match(message) {
        return Some(LogEvent::Ready);
    }
    if let Some(c) = JOIN.captures(message) {
        return Some(LogEvent::Joined(c[1].to_string()));
    }
    if let Some(c) = LEFT.captures(message) {
        return Some(LogEvent::Left(c[1].to_string()));
    }
    if let Some(c) = LIST.captures(message) {
        let names = c[1].split(',').map(str::trim).filter(|n| valid_player(n)).map(str::to_string).collect();
        return Some(LogEvent::Online(names));
    }
    if message == "Stopping server" || message == "Stopping the server" {
        return Some(LogEvent::Stopping);
    }
    if message.starts_with("You need to agree to the EULA") {
        return Some(LogEvent::NeedsEula);
    }
    None
}

// ---- Installing ------------------------------------------------------------

pub struct Installed {
    pub start_jar: String,
    pub start_args: String,
    pub loader_version: Option<String>,
}

type Log<'a> = &'a (dyn Fn(String) + Send + Sync);

/// The Java this server runs on: its own choice, or Mojang's runtime for the version.
pub async fn java_for(net: &Net, paths: &Paths, server: &Hosted, report: &Report) -> Result<PathBuf> {
    let own = server.java_path.trim();
    if !own.is_empty() {
        let path = PathBuf::from(own);
        if !path.exists() {
            bail!("Java bulunamadı: {own}");
        }
        return Ok(game::console_java(&path));
    }
    stage(report, "Java hazırlanıyor");
    game::runtime_for(net, paths, &server.version, report).await
}

async fn vanilla_jar(net: &Net, paths: &Paths, version: &str, dir: &Path, report: &Report) -> Result<()> {
    stage(report, "Sunucu dosyası indiriliyor");
    let json = game::ensure_vanilla(net, paths, version).await?;
    let server = json
        .downloads
        .and_then(|d| d.server)
        .ok_or_else(|| anyhow!("{version} sürümünün resmî sunucusu yok"))?;
    let item = Download { url: server.url, path: dir.join("server.jar"), sha1: server.sha1, size: server.size };
    net.download_all(vec![item], report, false).await
}

/// Downloads to a fresh temporary file and only replaces `target` once the checksum matches.
async fn fetch_checked(net: &Net, url: &str, target: &Path, size: Option<u64>, check: Option<(&str, &str)>, report: &Report) -> Result<()> {
    let mut partial = target.as_os_str().to_owned();
    partial.push(".download");
    let partial = PathBuf::from(partial);
    let _ = tokio::fs::remove_file(&partial).await;
    let item = Download { url: url.to_string(), path: partial.clone(), sha1: None, size };
    net.download_all(vec![item], report, false).await?;
    if let Some((algo, expected)) = check {
        let bytes = tokio::fs::read(&partial).await?;
        let sha256 = algo == "sha256";
        let actual = tokio::task::spawn_blocking(move || {
            if sha256 {
                use sha2::Digest;
                hex::encode(sha2::Sha256::digest(&bytes))
            } else {
                use md5::Digest;
                hex::encode(md5::Md5::digest(&bytes))
            }
        })
        .await?;
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = tokio::fs::remove_file(&partial).await;
            bail!("İndirilen dosya bozuk çıktı, tekrar dene");
        }
    }
    tokio::fs::rename(&partial, target).await?;
    Ok(())
}

fn host_of(url: &str) -> String {
    reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

async fn paper_jar(net: &Net, version: &str, dir: &Path, report: &Report) -> Result<String> {
    stage(report, "Paper indiriliyor");
    let build: Value = net
        .json(&format!("{PAPER_API}/versions/{}/builds/latest", urlencoding::encode(version)))
        .await
        .with_context(|| format!("Paper {version} için indirme bulunamadı"))?;
    let file = &build["downloads"]["server:default"];
    let url = file["url"].as_str().ok_or_else(|| anyhow!("Paper indirme adresi yok"))?;
    if !host_of(url).ends_with("papermc.io") {
        bail!("Güvenilmeyen indirme adresi: {url}");
    }
    let sha256 = file["checksums"]["sha256"].as_str().ok_or_else(|| anyhow!("Paper sağlama değeri yok"))?;
    fetch_checked(net, url, &dir.join("server.jar"), file["size"].as_u64(), Some(("sha256", sha256)), report).await?;
    Ok(build["id"].as_u64().map(|n| n.to_string()).unwrap_or_default())
}

async fn purpur_jar(net: &Net, version: &str, dir: &Path, report: &Report) -> Result<String> {
    stage(report, "Purpur indiriliyor");
    let v = urlencoding::encode(version);
    let latest: Value = net.json(&format!("{PURPUR_API}/{v}/latest")).await.with_context(|| format!("Purpur {version} için indirme bulunamadı"))?;
    let build = latest["build"].as_str().ok_or_else(|| anyhow!("Purpur yapı numarası yok"))?;
    let md5 = latest["md5"].as_str().ok_or_else(|| anyhow!("Purpur sağlama değeri yok"))?;
    let url = format!("{PURPUR_API}/{v}/{}/download", urlencoding::encode(build));
    fetch_checked(net, &url, &dir.join("server.jar"), None, Some(("md5", md5)), report).await?;
    Ok(build.to_string())
}

async fn stable_fabric_installer(net: &Net) -> Result<String> {
    let list: Vec<Value> = net.json(&format!("{FABRIC_META}/versions/installer")).await.context("Fabric bilgisi alınamadı")?;
    list.iter()
        .find(|v| v["stable"].as_bool().unwrap_or(false))
        .or(list.first())
        .and_then(|v| v["version"].as_str().map(str::to_string))
        .ok_or_else(|| anyhow!("Fabric kurulum aracı bulunamadı"))
}

/// Runs a Java tool (an installer) without a window, sending what it prints to `log`.
async fn run_java(java: &Path, args: &[String], cwd: &Path, log: Log<'_>) -> Result<i32> {
    let mut child = tokio::process::Command::new(java)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .context("Java başlatılamadı")?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("stdout yok"))?;
    let stderr = child.stderr.take().ok_or_else(|| anyhow!("stderr yok"))?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let (a, b) = (tx.clone(), tx);
    tokio::spawn(game::pump(stdout, move |l| { let _ = a.send(l); }));
    tokio::spawn(game::pump(stderr, move |l| { let _ = b.send(l); }));
    // Lines are forwarded here so `log` doesn't have to be 'static.
    let wait = child.wait();
    tokio::pin!(wait);
    loop {
        tokio::select! {
            line = rx.recv() => match line {
                Some(line) => log(line),
                None => return Ok(wait.await?.code().unwrap_or(-1)),
            },
            status = &mut wait => {
                while let Ok(line) = rx.try_recv() {
                    log(line);
                }
                return Ok(status?.code().unwrap_or(-1));
            }
        }
    }
}

/// Moves everything from `from` into `to`, replacing what's there.
fn move_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)?.flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() && target.is_dir() {
            move_tree(&entry.path(), &target)?;
            continue;
        }
        if target.is_dir() {
            std::fs::remove_dir_all(&target)?;
        } else if target.exists() {
            std::fs::remove_file(&target)?;
        }
        std::fs::rename(entry.path(), &target)?;
    }
    Ok(())
}

/// Forge and NeoForge from 1.17 start through an argument file their run.bat names.
pub fn args_file_from_script(script: &str) -> Option<String> {
    script.split_whitespace().find_map(|t| {
        let path = t.trim_matches('"').strip_prefix('@')?;
        path.ends_with("win_args.txt").then(|| path.replace('\\', "/"))
    })
}

/// Older Forge leaves a runnable `forge-<game>-<version>.jar` instead.
fn forge_jar(dir: &Path) -> Option<String> {
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|n| {
        let lower = n.to_lowercase();
        lower.starts_with("forge-") && lower.ends_with(".jar") && !lower.contains("installer")
    })
}

async fn forge_install(net: &Net, paths: &Paths, server: &Hosted, dir: &Path, report: &Report, log: Log<'_>) -> Result<Installed> {
    let l = loader(server.kind).expect("forge kinds have a loader");
    let name = label(server.kind);
    let version = match &server.loader_version {
        Some(v) => v.clone(),
        None => forge::latest(net, l, &server.version).await?,
    };
    let java = java_for(net, paths, server, report).await?;
    let scratch = dir.join(INSTALL_DIR);
    tokio::fs::create_dir_all(&scratch).await?;
    let installer = scratch.join("installer.jar");
    stage(report, &format!("{name} kurulum paketi indiriliyor"));
    let mut failure = anyhow!("kurulum paketi bulunamadı");
    let mut found = false;
    for url in forge::installer_urls(l, &server.version, &version) {
        let _ = tokio::fs::remove_file(&installer).await;
        match net.download_all(vec![Download { url, path: installer.clone(), sha1: None, size: None }], report, false).await {
            Ok(()) => {
                found = true;
                break;
            }
            Err(e) => failure = e,
        }
    }
    if !found {
        return Err(failure.context(format!("{name} {version} kurulum paketi indirilemedi")));
    }
    stage(report, &format!("{name} kuruluyor, birkaç dakika sürebilir"));
    let args = vec!["-jar".to_string(), installer.to_string_lossy().into_owned(), "--installServer".to_string()];
    let code = run_java(&java, &args, dir, log).await?;
    let _ = tokio::fs::remove_dir_all(&scratch).await;
    if code != 0 {
        bail!("{name} kurulumu başarısız oldu (çıkış kodu {code}). Ayrıntılar konsolda.");
    }
    let script = std::fs::read_to_string(dir.join("run.bat")).unwrap_or_default();
    let (start_jar, start_args) = match args_file_from_script(&script) {
        Some(file) if dir.join(&file).exists() => (String::new(), file),
        _ => (forge_jar(dir).ok_or_else(|| anyhow!("{name} kuruldu ama başlatma dosyası bulunamadı"))?, String::new()),
    };
    Ok(Installed { start_jar, start_args, loader_version: Some(version) })
}

async fn quilt_install(net: &Net, paths: &Paths, server: &Hosted, dir: &Path, report: &Report, log: Log<'_>) -> Result<Installed> {
    let version = match &server.loader_version {
        Some(v) => v.clone(),
        None => game::latest_loader(net, Loader::Quilt, &server.version).await?,
    };
    let java = java_for(net, paths, server, report).await?;
    stage(report, "Quilt kurulum aracı indiriliyor");
    let list: Vec<Value> = net.json(&format!("{QUILT_META}/versions/installer")).await.context("Quilt bilgisi alınamadı")?;
    let newest = list.first().ok_or_else(|| anyhow!("Quilt kurulum aracı bulunamadı"))?;
    let url = newest["url"].as_str().ok_or_else(|| anyhow!("Quilt kurulum aracı bulunamadı"))?;
    if !host_of(url).ends_with("quiltmc.org") {
        bail!("Güvenilmeyen indirme adresi: {url}");
    }
    let scratch = dir.join(INSTALL_DIR);
    let _ = tokio::fs::remove_dir_all(&scratch).await;
    tokio::fs::create_dir_all(&scratch).await?;
    let installer = scratch.join("quilt-installer.jar");
    let sha1 = newest["hashes"]["sha1"].as_str().map(str::to_string);
    net.download_all(vec![Download { url: url.to_string(), path: installer.clone(), sha1, size: newest["file_size"].as_u64() }], report, false).await?;

    stage(report, "Quilt kuruluyor");
    let args = vec![
        "-jar".to_string(),
        installer.to_string_lossy().into_owned(),
        "install".to_string(),
        "server".to_string(),
        server.version.clone(),
        version.clone(),
        "--download-server".to_string(),
    ];
    let code = run_java(&java, &args, &scratch, log).await?;
    // The installer writes into a `server` folder under where it runs.
    let made = scratch.join("server");
    if code != 0 || !made.join("quilt-server-launch.jar").exists() {
        let _ = tokio::fs::remove_dir_all(&scratch).await;
        bail!("Quilt kurulumu başarısız oldu (çıkış kodu {code}). Ayrıntılar konsolda.");
    }
    let (from, to) = (made.clone(), dir.to_path_buf());
    tokio::task::spawn_blocking(move || move_tree(&from, &to)).await??;
    let _ = tokio::fs::remove_dir_all(&scratch).await;
    Ok(Installed { start_jar: "quilt-server-launch.jar".to_string(), start_args: String::new(), loader_version: Some(version) })
}

/// Fetches and sets up everything the server needs to start; safe to run again as a repair.
pub async fn install(net: &Net, paths: &Paths, server: &Hosted, dir: &Path, report: &Report, log: Log<'_>) -> Result<Installed> {
    tokio::fs::create_dir_all(dir).await?;
    let plain = |jar: &str, loader_version: Option<String>| Installed { start_jar: jar.to_string(), start_args: String::new(), loader_version };
    match server.kind {
        ServerKind::Vanilla => {
            vanilla_jar(net, paths, &server.version, dir, report).await?;
            Ok(plain("server.jar", None))
        }
        ServerKind::Fabric => {
            let version = match &server.loader_version {
                Some(v) => v.clone(),
                None => game::latest_loader(net, Loader::Fabric, &server.version).await?,
            };
            let installer = stable_fabric_installer(net).await?;
            // The launcher looks for the game's own server jar first, so the first start needs no extra download.
            vanilla_jar(net, paths, &server.version, dir, report).await?;
            stage(report, "Fabric indiriliyor");
            let url = format!("{FABRIC_META}/versions/loader/{}/{version}/{installer}/server/jar", urlencoding::encode(&server.version));
            fetch_checked(net, &url, &dir.join("fabric-server-launch.jar"), None, None, report).await?;
            std::fs::write(dir.join("fabric-server-launcher.properties"), "serverJar=server.jar\n")?;
            Ok(plain("fabric-server-launch.jar", Some(version)))
        }
        ServerKind::Paper => {
            let build = paper_jar(net, &server.version, dir, report).await?;
            Ok(plain("server.jar", Some(build)))
        }
        ServerKind::Purpur => {
            let build = purpur_jar(net, &server.version, dir, report).await?;
            Ok(plain("server.jar", Some(build)))
        }
        ServerKind::Quilt => quilt_install(net, paths, server, dir, report, log).await,
        ServerKind::Forge | ServerKind::NeoForge => forge_install(net, paths, server, dir, report, log).await,
    }
}

/// Java arguments: memory, UTF-8 console streams (Windows would otherwise use its local code page),
/// the Log4Shell switch for old versions, the start target, and `nogui`.
pub fn command(server: &Hosted, dir: &Path) -> Vec<String> {
    let mb = server.memory_mb.clamp(512, 1 << 20);
    let mut args = vec![format!("-Xmx{mb}M"), format!("-Xms{}M", (mb / 2).clamp(512, mb))];
    args.extend(
        ["-Dfile.encoding=UTF-8", "-Dstdout.encoding=UTF-8", "-Dstderr.encoding=UTF-8", "-Dlog4j2.formatMsgNoLookups=true"].map(str::to_string),
    );
    if server.jvm_args.trim().is_empty() {
        args.extend(game::PERFORMANCE_FLAGS.iter().map(|s| s.to_string()));
    } else {
        args.extend(game::split_command(&server.jvm_args));
    }
    if !server.start_args.is_empty() {
        if dir.join("user_jvm_args.txt").exists() {
            args.push("@user_jvm_args.txt".to_string());
        }
        args.push(format!("@{}", server.start_args));
    } else {
        args.push("-jar".to_string());
        args.push(server.start_jar.clone());
    }
    args.push("nogui".to_string());
    args
}

// ---- Worlds ----------------------------------------------------------------

/// The world folder from `level-name`; refuses names that would point outside the server.
pub fn level_folder(dir: &Path) -> Result<String> {
    let name = read_properties(dir).get("level-name").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "world".into());
    worlds::resolve(dir, &name).map_err(|_| anyhow!("level-name ayarı geçersiz: {name}"))?;
    Ok(name)
}

/// Paper and Purpur keep the Nether and the End in their own folders beside the world.
pub fn world_folders(level: &str, kind: ServerKind) -> Vec<String> {
    if takes_plugins(kind) {
        vec![level.to_string(), format!("{level}_nether"), format!("{level}_the_end")]
    } else {
        vec![level.to_string()]
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HostBackup {
    pub file: String,
    pub created: u64,
    pub size: u64,
}

fn zip_folder(zip: &mut zip::ZipWriter<File>, root: &Path, dir: &Path, options: zip::write::SimpleFileOptions) -> Result<()> {
    for entry in std::fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            zip_folder(zip, root, &path, options)?;
        } else if entry.file_name() != "session.lock" {
            let rel = path.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
            zip.start_file(rel, options)?;
            std::io::copy(&mut File::open(&path)?, zip)?;
        }
    }
    Ok(())
}

/// One zip holding every folder of the world, named `<level>__<seconds>.zip`.
pub fn backup_world(dir: &Path, kind: ServerKind, now: u64) -> Result<HostBackup> {
    let level = level_folder(dir)?;
    let folders: Vec<String> = world_folders(&level, kind).into_iter().filter(|f| dir.join(f).join("level.dat").exists() || dir.join(f).is_dir()).collect();
    if !dir.join(&level).join("level.dat").exists() {
        bail!("Henüz dünya yok: sunucu ilk açılışta oluşturur");
    }
    let backups = dir.join(BACKUP_DIR);
    std::fs::create_dir_all(&backups)?;
    let file = (0..)
        .map(|n| if n == 0 { format!("{level}__{now}.zip") } else { format!("{level}__{now}-{n}.zip") })
        .find(|f| !backups.join(f).exists())
        .expect("unbounded range");
    let target = backups.join(&file);
    let mut partial = target.as_os_str().to_owned();
    partial.push(".part");
    let partial = PathBuf::from(partial);
    {
        let mut zip = zip::ZipWriter::new(File::create(&partial)?);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for folder in &folders {
            zip_folder(&mut zip, dir, &dir.join(folder), options)?;
        }
        zip.finish()?;
    }
    std::fs::rename(&partial, &target)?;
    Ok(HostBackup { file, created: now, size: std::fs::metadata(&target)?.len() })
}

pub fn list_backups(dir: &Path) -> Vec<HostBackup> {
    let mut out: Vec<HostBackup> = std::fs::read_dir(dir.join(BACKUP_DIR))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let stem = file.strip_suffix(".zip")?;
            let created = stem.rsplit_once("__").and_then(|(_, t)| t.split('-').next()?.parse().ok());
            let meta = e.metadata().ok()?;
            let modified = meta.modified().ok().and_then(|m| m.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            Some(HostBackup { created: created.unwrap_or(modified), size: meta.len(), file })
        })
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(b.created));
    out
}

fn backup_path(dir: &Path, file: &str) -> Result<PathBuf> {
    let name = Path::new(file).file_name().and_then(|n| n.to_str());
    if name != Some(file) || !file.ends_with(".zip") {
        bail!("geçersiz yedek adı");
    }
    let path = dir.join(BACKUP_DIR).join(file);
    if !path.exists() {
        bail!("yedek bulunamadı");
    }
    Ok(path)
}

pub fn delete_backup(dir: &Path, file: &str) -> Result<()> {
    std::fs::remove_file(backup_path(dir, file)?)?;
    Ok(())
}

pub fn remove_world(dir: &Path, kind: ServerKind) -> Result<()> {
    let level = level_folder(dir)?;
    for folder in world_folders(&level, kind) {
        let path = dir.join(folder);
        if path.exists() {
            std::fs::remove_dir_all(path)?;
        }
    }
    Ok(())
}

/// Puts a backup back as the current world. Folders are mapped by their role, so a backup
/// made under another `level-name` still lands in the right place.
pub fn restore_backup(dir: &Path, kind: ServerKind, file: &str) -> Result<()> {
    let path = backup_path(dir, file)?;
    let base = file.strip_suffix(".zip").and_then(|s| s.rsplit_once("__")).map_or("world", |(b, _)| b).to_string();
    let level = level_folder(dir)?;
    let mut zip = zip::ZipArchive::new(File::open(&path)?).map_err(|_| anyhow!("yedek okunamadı"))?;
    remove_world(dir, kind)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(name) = entry.enclosed_name() else { continue };
        let mut parts = name.components();
        let Some(top) = parts.next().map(|c| c.as_os_str().to_string_lossy().into_owned()) else { continue };
        let rest = parts.as_path();
        let role = if top == base { Some(level.clone()) } else { top.strip_prefix(&base).map(|suffix| format!("{level}{suffix}")) };
        let Some(folder) = role.filter(|f| world_folders(&level, kind).contains(f) || *f == level) else { continue };
        if entry.is_dir() || rest.as_os_str().is_empty() {
            continue;
        }
        let out = dir.join(folder).join(rest);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::io::copy(&mut entry, &mut File::create(out)?)?;
    }
    Ok(())
}

/// Makes a singleplayer world the server's world. Paper and Purpur move its Nether and End
/// into their own folders by themselves on the next start.
pub fn import_world(dir: &Path, kind: ServerKind, saves: &Path, folder: &str) -> Result<()> {
    let source = worlds::resolve(saves, folder)?;
    if !source.join("level.dat").exists() {
        bail!("dünya bulunamadı");
    }
    let level = level_folder(dir)?;
    remove_world(dir, kind)?;
    worlds::copy_tree(&source, &dir.join(&level))
}

/// Copies the server's world into a profile as a singleplayer world, folding Paper's
/// separate Nether and End folders back in. Returns the new folder's name.
pub fn copy_world_to(dir: &Path, kind: ServerKind, saves: &Path, display: &str) -> Result<String> {
    let level = level_folder(dir)?;
    let source = dir.join(&level);
    if !source.join("level.dat").exists() {
        bail!("Henüz dünya yok: sunucu ilk açılışta oluşturur");
    }
    std::fs::create_dir_all(saves)?;
    let folder = worlds::free_folder(saves, display);
    let target = saves.join(&folder);
    worlds::copy_tree(&source, &target)?;
    if takes_plugins(kind) {
        for (side, dim) in [("_nether", "DIM-1"), ("_the_end", "DIM1")] {
            let from = dir.join(format!("{level}{side}")).join(dim);
            if from.is_dir() {
                worlds::copy_tree(&from, &target.join(dim))?;
            }
        }
    }
    let _ = worlds::rename(saves, &folder, display);
    Ok(folder)
}

// ---- Mods and plugins --------------------------------------------------------

fn zip_text(path: &Path, names: &[&str]) -> Option<String> {
    let mut zip = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    names.iter().find_map(|name| {
        let mut entry = zip.by_name(name).ok()?;
        let mut text = String::new();
        entry.read_to_string(&mut text).ok()?;
        Some(text.trim_start_matches('\u{feff}').to_string())
    })
}

/// Name and version from a plugin's plugin.yml (or paper-plugin.yml).
pub fn plugin_info(path: &Path) -> Option<(String, String)> {
    let text = zip_text(path, &["paper-plugin.yml", "plugin.yml"])?;
    let field = |key: &str| {
        text.lines().find_map(|line| {
            if line.starts_with([' ', '\t']) {
                return None;
            }
            let (k, v) = line.split_once(':')?;
            (k.trim() == key).then(|| v.trim().trim_matches(['"', '\'']).to_string()).filter(|v| !v.is_empty())
        })
    };
    Some((field("name")?, field("version").unwrap_or_default()))
}

/// Whether a mod says it only runs on the client (minimaps, shader loaders and the like).
pub fn client_only(path: &Path) -> bool {
    let lenient = |t: &str| serde_json::from_str::<Value>(t).or_else(|_| serde_json::from_str(&t.replace(['\n', '\r', '\t'], " "))).ok();
    if let Some(v) = zip_text(path, &["fabric.mod.json"]).and_then(|t| lenient(&t)) {
        if v["environment"] == "client" {
            return true;
        }
    }
    if let Some(v) = zip_text(path, &["quilt.mod.json"]).and_then(|t| lenient(&t)) {
        if v["minecraft"]["environment"] == "client" {
            return true;
        }
    }
    if let Some(t) = zip_text(path, &["META-INF/neoforge.mods.toml", "META-INF/mods.toml"]) {
        return t.lines().any(|l| {
            let compact: String = l.chars().filter(|c| !c.is_whitespace()).collect();
            compact.starts_with("clientSideOnly=true")
        });
    }
    false
}

/// Modrinth's word on which projects can run on a server: project id -> "required" / "optional" / "unsupported".
pub async fn server_sides(net: &Net, ids: &[String]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for chunk in ids.chunks(100) {
        let Ok(list) = serde_json::to_string(chunk) else { continue };
        let url = format!("{MODRINTH}/projects?ids={}", urlencoding::encode(&list));
        let Ok(projects) = net.json::<Vec<Value>>(&url).await else { continue };
        for p in projects {
            if let (Some(id), Some(side)) = (p["id"].as_str(), p["server_side"].as_str()) {
                out.insert(id.to_string(), side.to_string());
            }
        }
    }
    out
}

// ---- Addresses ---------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Address {
    pub label: String,
    pub ip: String,
    /// "lan" for the home network, "vpn" for Radmin VPN, Hamachi and the like.
    pub kind: &'static str,
}

/// Names friends recognise for the virtual networks people play over.
fn vpn_name(adapter: &str, ip: std::net::Ipv4Addr) -> Option<&'static str> {
    let a = adapter.to_lowercase();
    let o = ip.octets();
    if a.contains("radmin") || o[0] == 26 {
        Some("Radmin VPN")
    } else if a.contains("hamachi") || o[0] == 25 {
        Some("Hamachi")
    } else if a.contains("zerotier") {
        Some("ZeroTier")
    } else if a.contains("tailscale") || (o[0] == 100 && (64..128).contains(&o[1])) {
        Some("Tailscale")
    } else {
        None
    }
}

/// This PC's IPv4 addresses that others could reach it on, VPNs labelled.
pub fn lan_addresses() -> Vec<Address> {
    let networks = sysinfo::Networks::new_with_refreshed_list();
    let mut out: Vec<Address> = Vec::new();
    for (name, data) in &networks {
        let lower = name.to_lowercase();
        // Virtual switches for WSL, Hyper-V and VM software aren't reachable by friends.
        if ["vethernet", "virtualbox", "vmware", "loopback", "bluetooth", "wsl"].iter().any(|v| lower.contains(v)) {
            continue;
        }
        for net in data.ip_networks() {
            let std::net::IpAddr::V4(ip) = net.addr else { continue };
            if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_multicast() {
                continue;
            }
            let (label, kind) = match vpn_name(name, ip) {
                Some(vpn) => (vpn.to_string(), "vpn"),
                None => (name.clone(), "lan"),
            };
            if !out.iter().any(|a| a.ip == ip.to_string()) {
                out.push(Address { label, ip: ip.to_string(), kind });
            }
        }
    }
    out.sort_by_key(|a| (a.kind != "lan", a.label.clone()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keykus-host-{name}-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn properties_keep_everything_they_dont_change() {
        let dir = temp("props");
        std::fs::write(
            dir.join("server.properties"),
            "#Minecraft server properties\n#Sat Nov 15 2026\nenable-jmx-monitoring=false\nmotd=A Minecraft Server\ngenerator-settings={}\nlevel-type=minecraft\\:normal\nserver-port=25565\n",
        )
        .unwrap();
        let mut changes = BTreeMap::new();
        changes.insert("motd".to_string(), "Şenol'un sunucusu: hoş geldin!\n§aYeşil".to_string());
        changes.insert("server-port".to_string(), "25570".to_string());
        changes.insert("pvp".to_string(), "false".to_string());
        write_properties(&dir, &changes).unwrap();

        let text = std::fs::read_to_string(dir.join("server.properties")).unwrap();
        assert!(text.is_ascii(), "non-ASCII must be escaped: {text}");
        assert!(text.starts_with("#Minecraft server properties\n#Sat Nov 15 2026\nenable-jmx-monitoring=false\n"));
        assert!(text.contains("generator-settings={}\n"));
        assert!(text.contains("motd=\\u015Eenol'un sunucusu\\: ho\\u015F geldin\\!\\n\\u00A7aYe\\u015Fil\n"));
        assert!(text.ends_with("pvp=false\n"));

        let read = read_properties(&dir);
        assert_eq!(read["motd"], "Şenol'un sunucusu: hoş geldin!\n§aYeşil");
        assert_eq!(read["server-port"], "25570");
        assert_eq!(read["level-type"], "minecraft:normal");
        assert_eq!(normalize_property("level-type", &read["level-type"]), "normal");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn properties_written_raw_in_utf8_or_latin1_are_read() {
        let dir = temp("utf8");
        std::fs::write(dir.join("server.properties"), "motd=Türkçe sunucu\nlevel-seed = 123\n").unwrap();
        assert_eq!(read_properties(&dir)["motd"], "Türkçe sunucu");
        assert_eq!(read_properties(&dir)["level-seed"], "123");
        std::fs::write(dir.join("server.properties"), b"motd=Caf\xe9\n").unwrap();
        assert_eq!(read_properties(&dir)["motd"], "Café");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn values_are_checked_and_written_for_the_version() {
        assert_eq!(check_property("gamemode", "creative", "1.21.4").unwrap(), "creative");
        assert_eq!(check_property("gamemode", "creative", "1.12.2").unwrap(), "1");
        assert_eq!(check_property("difficulty", "hard", "1.8.9").unwrap(), "3");
        assert_eq!(check_property("level-type", "large_biomes", "26.1").unwrap(), "minecraft:large_biomes");
        assert_eq!(check_property("level-type", "large_biomes", "1.16.5").unwrap(), "largebiomes");
        assert_eq!(check_property("server-port", " 25566 ", "1.21").unwrap(), "25566");
        assert!(check_property("server-port", "70000", "1.21").is_err());
        assert!(check_property("pvp", "yes", "1.21").is_err());
        assert!(check_property("rcon.password", "x", "1.21").is_err());
        assert!(check_property("motd", "a\nb\nc", "1.21").is_err());
        assert_eq!(normalize_property("gamemode", "2"), "adventure");
        assert_eq!(normalize_property("difficulty", "peaceful"), "peaceful");
        assert!(at_least("1.20.5-pre1", 1, 19));
        assert!(!at_least("1.13.2", 1, 14));
        assert!(at_least("24w14a", 1, 19));
    }

    #[test]
    fn eula_is_only_true_after_accepting() {
        let dir = temp("eula");
        assert!(!eula_accepted(&dir));
        std::fs::write(dir.join("eula.txt"), "eula=false\n").unwrap();
        assert!(!eula_accepted(&dir));
        accept_eula(&dir).unwrap();
        assert!(eula_accepted(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn player_lists_are_edited_like_the_server_writes_them() {
        let dir = temp("people");
        add_person(&dir, List::Ops, "Steve", "8667ba71-b85a-4004-af54-457a9734eed7", 0).unwrap();
        add_person(&dir, List::Ops, "steve", "8667ba71-b85a-4004-af54-457a9734eed7", 0).unwrap();
        add_person(&dir, List::Whitelist, "Alex", "ec561538-f3fd-461d-aff5-086b22154bce", 0).unwrap();
        add_person(&dir, List::Banned, "Griefer", "00000000-0000-0000-0000-000000000001", 1_700_000_000).unwrap();
        let ops: Vec<Value> = serde_json::from_slice(&std::fs::read(dir.join("ops.json")).unwrap()).unwrap();
        assert_eq!(ops.len(), 1, "same name twice is one entry");
        assert_eq!(ops[0]["level"], 4);
        assert_eq!(people(&dir, List::Whitelist)[0].name, "Alex");
        let bans: Vec<Value> = serde_json::from_slice(&std::fs::read(dir.join("banned-players.json")).unwrap()).unwrap();
        assert_eq!(bans[0]["created"], "2023-11-14 22:13:20 +0000");
        assert_eq!(bans[0]["expires"], "forever");
        assert!(remove_person(&dir, List::Ops, "STEVE").unwrap());
        assert!(!remove_person(&dir, List::Ops, "Steve").unwrap());
        assert!(people(&dir, List::Ops).is_empty());
        assert_eq!(List::Banned.command(false, "Griefer"), "pardon Griefer");
        assert_eq!(dashed("069a79f444e94726a5befca90e38aaf5"), "069a79f4-44e9-4726-a5be-fca90e38aaf5");
        assert_eq!(ban_time(0), "1970-01-01 00:00:00 +0000");
        assert!(valid_player(".BedrockGuy") && valid_player("a_b") && !valid_player("bad name") && !valid_player("seventeen_chars__"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn console_lines_become_events_and_chat_cant_fake_them() {
        use LogEvent::*;
        assert_eq!(log_event("[12:00:01] [Server thread/INFO]: Done (4.512s)! For help, type \"help\""), Some(Ready));
        assert_eq!(log_event("[12:00:01 INFO]: Done (12,3s)! For help, type \"help\""), Some(Ready));
        assert_eq!(log_event("[12:00:02] [Server thread/INFO]: Steve joined the game"), Some(Joined("Steve".into())));
        assert_eq!(log_event("[12:00:02] [Server thread/INFO] [minecraft/MinecraftServer]: Alex left the game"), Some(Left("Alex".into())));
        assert_eq!(log_event("[12:00:02 INFO]: .Bedrock_1 joined the game"), Some(Joined(".Bedrock_1".into())));
        assert_eq!(
            log_event("[12:00:03] [Server thread/INFO]: There are 2 of a max of 20 players online: Steve, Alex"),
            Some(Online(vec!["Steve".into(), "Alex".into()]))
        );
        assert_eq!(log_event("[12:00:03] [Server thread/INFO]: There are 0 of a max of 20 players online: "), Some(Online(vec![])));
        assert_eq!(log_event("[12:00:04] [Server thread/INFO]: Stopping server"), Some(Stopping));
        assert_eq!(log_event("[12:00:04] [Server thread/ERROR]: **** FAILED TO BIND TO PORT!"), Some(PortTaken));
        assert_eq!(log_event("[12:00:04] [main/INFO]: You need to agree to the EULA in order to run the server. Go to eula.txt for more info."), Some(NeedsEula));
        // Chat and /say put their own marker before the text.
        assert_eq!(log_event("[12:00:05] [Server thread/INFO]: <Steve> Alex joined the game"), None);
        assert_eq!(log_event("[12:00:05] [Server thread/INFO]: [Server] Alex joined the game"), None);
        assert_eq!(log_event("[12:00:05] [Server thread/INFO]: <Steve> hi ]: Alex joined the game"), None);
        assert_eq!(log_event("Alex joined the game"), None);
    }

    #[test]
    fn forge_start_file_comes_from_run_bat() {
        let script = "@echo off\r\nREM Forge requires a configured set of both JVM and program arguments.\r\njava @user_jvm_args.txt @libraries/net/minecraftforge/forge/1.20.1-47.3.0/win_args.txt %*\r\npause\r\n";
        assert_eq!(args_file_from_script(script).as_deref(), Some("libraries/net/minecraftforge/forge/1.20.1-47.3.0/win_args.txt"));
        assert_eq!(args_file_from_script("@echo off\njava -jar server.jar\n"), None);
    }

    #[test]
    fn command_has_memory_encoding_and_the_start_target() {
        let dir = temp("cmd");
        let mut server = Hosted { memory_mb: 4096, start_jar: "server.jar".into(), ..Default::default() };
        let args = command(&server, &dir);
        assert_eq!(&args[..2], ["-Xmx4096M", "-Xms2048M"]);
        assert!(args.contains(&"-Dstdout.encoding=UTF-8".to_string()));
        assert!(args.contains(&"-XX:+UseG1GC".to_string()));
        assert_eq!(&args[args.len() - 3..], ["-jar", "server.jar", "nogui"]);

        server.jvm_args = "-XX:+UseZGC".into();
        server.start_args = "libraries/net/neoforged/neoforge/21.1.1/win_args.txt".into();
        std::fs::write(dir.join("user_jvm_args.txt"), "# empty\n").unwrap();
        let args = command(&server, &dir);
        assert!(!args.contains(&"-XX:+UseG1GC".to_string()), "own flags replace the defaults");
        assert_eq!(&args[args.len() - 4..], ["-XX:+UseZGC", "@user_jvm_args.txt", "@libraries/net/neoforged/neoforge/21.1.1/win_args.txt", "nogui"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn make_world(dir: &Path, folder: &str, marker: &str) {
        let world = dir.join(folder);
        std::fs::create_dir_all(world.join("region")).unwrap();
        std::fs::write(world.join("level.dat"), marker).unwrap();
        std::fs::write(world.join("region").join("r.0.0.mca"), marker).unwrap();
        std::fs::write(world.join("session.lock"), "lock").unwrap();
    }

    #[test]
    fn plugin_server_worlds_back_up_restore_and_fold_into_singleplayer() {
        let dir = temp("worlds");
        std::fs::write(dir.join("server.properties"), "level-name=world\n").unwrap();
        make_world(&dir, "world", "over");
        std::fs::create_dir_all(dir.join("world_nether").join("DIM-1").join("region")).unwrap();
        std::fs::write(dir.join("world_nether").join("DIM-1").join("region").join("r.0.0.mca"), "nether").unwrap();
        std::fs::create_dir_all(dir.join("world_the_end").join("DIM1").join("region")).unwrap();
        std::fs::write(dir.join("world_the_end").join("DIM1").join("region").join("r.0.0.mca"), "end").unwrap();

        let backup = backup_world(&dir, ServerKind::Paper, 1000).unwrap();
        assert_eq!(backup.file, "world__1000.zip");
        assert_eq!(list_backups(&dir)[0].created, 1000);

        // A different level name: the backup's folders follow it.
        std::fs::write(dir.join("server.properties"), "level-name=yeni\n").unwrap();
        restore_backup(&dir, ServerKind::Paper, &backup.file).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("yeni").join("level.dat")).unwrap(), "over");
        assert_eq!(std::fs::read_to_string(dir.join("yeni_nether").join("DIM-1").join("region").join("r.0.0.mca")).unwrap(), "nether");
        assert!(!dir.join("yeni").join("session.lock").exists());

        let saves = dir.join("saves");
        let folder = copy_world_to(&dir, ServerKind::Paper, &saves, "Arkadaş Sunucusu").unwrap();
        assert_eq!(folder, "Arkadaş Sunucusu");
        assert_eq!(std::fs::read_to_string(saves.join(&folder).join("DIM1").join("region").join("r.0.0.mca")).unwrap(), "end");

        make_world(&saves, "Tek", "single");
        import_world(&dir, ServerKind::Paper, &saves, "Tek").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("yeni").join("level.dat")).unwrap(), "single");
        assert!(!dir.join("yeni_nether").exists(), "the old Nether goes with the old world");
        assert!(backup_path(&dir, "../x.zip").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn jar(dir: &Path, name: &str, entries: &[(&str, &str)]) -> PathBuf {
        let path = dir.join(name);
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        for (entry, text) in entries {
            zip.start_file(*entry, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn jars_say_what_they_are() {
        let dir = temp("jars");
        let minimap = jar(&dir, "map.jar", &[("fabric.mod.json", r#"{"id":"map","environment":"client"}"#)]);
        let lithium = jar(&dir, "lithium.jar", &[("fabric.mod.json", r#"{"id":"lithium","environment":"*"}"#)]);
        let quilt = jar(&dir, "q.jar", &[("quilt.mod.json", r#"{"quilt_loader":{},"minecraft":{"environment":"client"}}"#)]);
        let forge = jar(&dir, "f.jar", &[("META-INF/mods.toml", "modLoader=\"javafml\"\nclientSideOnly = true\n")]);
        let plugin = jar(&dir, "p.jar", &[("plugin.yml", "name: EssentialsX\nversion: '2.21.0'\nmain: x\ncommands:\n  name: nope\n")]);
        assert!(client_only(&minimap) && client_only(&quilt) && client_only(&forge));
        assert!(!client_only(&lithium) && !client_only(&plugin));
        assert_eq!(plugin_info(&plugin), Some(("EssentialsX".to_string(), "2.21.0".to_string())));
        assert_eq!(plugin_info(&lithium), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn vpn_addresses_get_their_names() {
        assert_eq!(vpn_name("Ethernet 3", "26.10.20.30".parse().unwrap()), Some("Radmin VPN"));
        assert_eq!(vpn_name("Hamachi", "25.1.2.3".parse().unwrap()), Some("Hamachi"));
        assert_eq!(vpn_name("Wi-Fi", "192.168.1.20".parse().unwrap()), None);
        assert_eq!(vpn_name("Tailscale", "100.101.1.2".parse().unwrap()), Some("Tailscale"));
    }

    #[test]
    fn upgrades_only_go_forward() {
        assert!(newer("1.21.5", "1.21.4") && newer("26.1", "1.21.11") && newer("1.21.10", "1.21.9"));
        assert!(!newer("1.20.6", "1.21") && !newer("1.21.4", "1.21.4"));
    }

    #[test]
    fn newest_versions_come_first() {
        let mut list = vec!["1.9.4", "1.21.11", "26.1.2", "1.21.4", "26.3"];
        list.sort_by_key(|v| std::cmp::Reverse(version_key(v)));
        assert_eq!(list, ["26.3", "26.1.2", "1.21.11", "1.21.4", "1.9.4"]);
    }
}
