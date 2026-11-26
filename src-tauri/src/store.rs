//! Launcher state persisted to `launcher.json`.

use anyhow::Result;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Loader {
    #[default]
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    #[default]
    Modrinth,
    CurseForge,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Modrinth => "modrinth",
            Source::CurseForge => "curseforge",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Mod,
    ResourcePack,
    Shader,
    Modpack,
}

/// Which modpack a profile was built from, so it can be updated later.
#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PackRef {
    pub source: Option<Source>,
    pub project: String,
    pub version: String,
    pub version_name: String,
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub version: String,
    pub loader: Loader,
    pub loader_version: Option<String>,
    /// 0 means "use the global setting".
    pub memory_mb: u32,
    pub icon: String,
    pub last_played: u64,
    pub play_seconds: u64,
    /// Empty means "use the global setting".
    pub java_path: String,
    pub jvm_args: String,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub pack: Option<PackRef>,
    pub pinned: bool,
    pub group: String,
    pub notes: String,
    /// Shell commands run before the game starts and after it exits.
    pub pre_launch: String,
    pub post_exit: String,
    /// Program the game is started through, such as a profiler.
    pub wrapper: String,
    /// One KEY=VALUE per line.
    pub env_vars: String,
    /// Server to enter as soon as the game opens.
    pub join_server: String,
}

/// What a hosted server runs: the plain game, a mod loader, or a plugin platform.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum ServerKind {
    #[default]
    Vanilla,
    Paper,
    Purpur,
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

/// A server hosted on this PC; its files live in `servers/<id>`.
#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Hosted {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: ServerKind,
    /// The loader version, or the Paper/Purpur build, that was installed.
    pub loader_version: Option<String>,
    pub memory_mb: u32,
    /// Empty means Mojang's Java for this version.
    pub java_path: String,
    pub jvm_args: String,
    pub icon: String,
    pub created: u64,
    pub last_started: u64,
    pub run_seconds: u64,
    /// Starts it again when it stops without being asked to.
    pub auto_restart: bool,
    pub installed: bool,
    /// How to start it, as the install left it: a jar run with `-jar`, or an argument file (Forge and NeoForge).
    pub start_jar: String,
    pub start_args: String,
    /// The profile it was made from, offered first when joining.
    pub profile_id: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum AccountKind {
    #[default]
    Offline,
    Microsoft,
    Yggdrasil,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Account {
    pub id: String,
    pub name: String,
    pub uuid: String,
    pub skin: Option<String>,
    pub slim: bool,
    pub cape: Option<String>,
    pub kind: AccountKind,
    /// API address and display name of a Yggdrasil service.
    pub service: String,
    pub service_name: String,
}

/// Where the launcher window was last, in physical position and logical size.
#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub memory_mb: u32,
    pub java_path: String,
    pub jvm_args: String,
    pub hide_on_launch: bool,
    pub show_snapshots: bool,
    pub width: u32,
    pub height: u32,
    pub theme: String,
    pub onboarded: bool,
    pub curseforge_key: String,
    pub auto_backup: bool,
    pub performance_jvm: bool,
    pub game_language: String,
    pub window: Option<WindowState>,
    pub show_old: bool,
    /// "normal", "above" or "high".
    pub priority: String,
    /// 0 means the built-in default.
    pub max_downloads: u32,
    pub proxy: String,
    /// Look and layout choices; only the interface reads these, so it owns their shape.
    pub appearance: serde_json::Value,
    pub microsoft_client_id: String,
    /// Looks up pictures of this PC's parts online, which sends their model names out.
    pub hardware_photos: bool,
    pub image_search_key: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            memory_mb: 4096,
            java_path: String::new(),
            jvm_args: String::new(),
            hide_on_launch: false,
            show_snapshots: false,
            width: 0,
            height: 0,
            theme: "koyu".to_string(),
            onboarded: false,
            curseforge_key: String::new(),
            auto_backup: true,
            performance_jvm: true,
            game_language: "tr_tr".to_string(),
            window: None,
            show_old: false,
            priority: "normal".to_string(),
            max_downloads: 0,
            proxy: String::new(),
            appearance: serde_json::Value::Null,
            microsoft_client_id: String::new(),
            hardware_photos: true,
            image_search_key: String::new(),
        }
    }
}

/// One run of the game, shown in the profile's history.
#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub profile_id: String,
    pub at: u64,
    pub seconds: u64,
    pub outcome: String,
    pub code: Option<i32>,
}

const MAX_HISTORY: usize = 200;

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Data {
    pub profiles: Vec<Profile>,
    pub accounts: Vec<Account>,
    pub selected_profile: Option<String>,
    pub selected_account: Option<String>,
    pub settings: Settings,
    pub history: Vec<Session>,
    pub bedrock: BedrockStats,
    pub hosted: Vec<Hosted>,
}

/// Play time for Bedrock Edition, which has no profile of its own.
#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct BedrockStats {
    pub seconds: u64,
    pub last_played: u64,
}

impl Data {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn push_session(&mut self, session: Session) {
        self.history.push(session);
        if self.history.len() > MAX_HISTORY {
            let extra = self.history.len() - MAX_HISTORY;
            self.history.drain(..extra);
        }
    }
}

/// A sensible default heap for a machine of this size.
pub fn recommended_memory(total_mb: u64) -> u32 {
    match total_mb {
        0..=4096 => 2048,
        4097..=8192 => 4096,
        8193..=16384 => 6144,
        _ => 8192,
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Unique within this run even when called many times in one clock tick (Windows' clock moves in 100 ns steps).
pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let mut prev = LAST.load(Ordering::Relaxed);
    loop {
        let next = nanos.max(prev + 1);
        match LAST.compare_exchange_weak(prev, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return format!("{next:x}"),
            Err(seen) => prev = seen,
        }
    }
}

pub fn valid_username(name: &str) -> bool {
    (3..=16).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Same derivation the game uses for offline players, so saves stay tied to the name.
pub fn offline_uuid(name: &str) -> String {
    let mut bytes: [u8; 16] = Md5::digest(format!("OfflinePlayer:{name}")).into();
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    hex::encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_made_in_one_tick_differ() {
        let ids: std::collections::HashSet<String> = (0..10_000).map(|_| new_id()).collect();
        assert_eq!(ids.len(), 10_000);
    }

    #[test]
    fn offline_uuid_matches_known_value() {
        // Notch's well-known offline UUID: b50ad385-829d-3141-a216-7e7d7539ba7f
        assert_eq!(offline_uuid("Notch"), "b50ad385829d3141a2167e7d7539ba7f");
    }

    #[test]
    fn usernames() {
        assert!(valid_username("Keykus_01"));
        assert!(!valid_username("ab"));
        assert!(!valid_username("türkçe"));
        assert!(!valid_username("seventeen_chars__"));
    }

    #[test]
    fn memory_recommendation_scales() {
        assert_eq!(recommended_memory(3900), 2048);
        assert_eq!(recommended_memory(8000), 4096);
        assert_eq!(recommended_memory(16000), 6144);
        assert_eq!(recommended_memory(32000), 8192);
    }

    #[test]
    fn history_is_capped() {
        let mut d = Data::default();
        for i in 0..(MAX_HISTORY + 5) {
            d.push_session(Session { at: i as u64, ..Default::default() });
        }
        assert_eq!(d.history.len(), MAX_HISTORY);
        assert_eq!(d.history[0].at, 5);
    }
}
