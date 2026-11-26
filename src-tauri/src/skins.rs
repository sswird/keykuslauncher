//! Offline skins: a local texture library, plus the small Yggdrasil-compatible server and
//! authlib-injector agent that make the game actually show them.

use crate::net::Net;
use crate::paths::Paths;
use crate::store::Account;
use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::{DecodePrivateKey, EncodePrivateKey, EncodePublicKey, LineEnding};
use rsa::signature::{SignatureEncoding, Signer};
use rsa::{RsaPrivateKey, RsaPublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const AGENT_INDEX: &str = "https://authlib-injector.yushi.moe/artifact/latest.json";
const MAX_TEXTURE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum TextureKind {
    Skin,
    Cape,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    pub hash: String,
    pub name: String,
    pub kind: TextureKind,
    #[serde(default)]
    pub slim: bool,
}

fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    Some((width, height))
}

/// The game discards any skin that isn't exactly one of these two sizes.
fn validate(bytes: &[u8], kind: TextureKind) -> Result<()> {
    if bytes.len() > MAX_TEXTURE_BYTES {
        bail!("Dosya çok büyük");
    }
    let (w, h) = png_size(bytes).ok_or_else(|| anyhow!("Bu dosya PNG değil"))?;
    let ok = match kind {
        TextureKind::Skin => matches!((w, h), (64, 64) | (64, 32)),
        TextureKind::Cape => (22..=512).contains(&w) && (17..=256).contains(&h),
    };
    if !ok {
        match kind {
            TextureKind::Skin => bail!("Skin 64x64 ya da 64x32 olmalı, bu dosya {w}x{h}"),
            TextureKind::Cape => bail!("Pelerin 64x32 ölçülerinde olmalı, bu dosya {w}x{h}"),
        }
    }
    Ok(())
}

fn library_file(paths: &Paths) -> PathBuf {
    paths.skins().join("library.json")
}

pub fn library(paths: &Paths) -> Vec<LibraryItem> {
    std::fs::read(library_file(paths))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn texture_path(paths: &Paths, hash: &str) -> Option<PathBuf> {
    valid_hash(hash).then(|| paths.skins().join(format!("{hash}.png")))
}

/// Validates and stores a texture; identical files share one library entry.
pub fn add_texture(paths: &Paths, bytes: &[u8], kind: TextureKind, name: &str, slim: bool) -> Result<LibraryItem> {
    validate(bytes, kind)?;
    let hash = hex::encode(Sha256::digest(bytes));
    std::fs::create_dir_all(paths.skins())?;
    std::fs::write(paths.skins().join(format!("{hash}.png")), bytes)?;

    let mut items = library(paths);
    let item = LibraryItem { hash: hash.clone(), name: name.to_string(), kind, slim };
    match items.iter_mut().find(|i| i.hash == hash) {
        Some(existing) => *existing = item.clone(),
        None => items.push(item.clone()),
    }
    std::fs::write(library_file(paths), serde_json::to_vec_pretty(&items)?)?;
    Ok(item)
}

pub fn remove_texture(paths: &Paths, hash: &str) -> Result<()> {
    let path = texture_path(paths, hash).ok_or_else(|| anyhow!("geçersiz doku"))?;
    let _ = std::fs::remove_file(path);
    let mut items = library(paths);
    items.retain(|i| i.hash != hash);
    std::fs::write(library_file(paths), serde_json::to_vec_pretty(&items)?)?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fetched {
    pub skin: Option<LibraryItem>,
    pub cape: Option<LibraryItem>,
}

/// Copies the skin (and cape, if any) of a real player by name.
pub async fn fetch_by_player(net: &Net, paths: &Paths, name: &str) -> Result<Fetched> {
    let name = name.trim();
    let profile: Value = net
        .json(&format!("https://api.mojang.com/users/profiles/minecraft/{}", urlencoding::encode(name)))
        .await
        .map_err(|_| anyhow!("{name} adında bir oyuncu bulunamadı"))?;
    let id = profile["id"].as_str().ok_or_else(|| anyhow!("{name} adında bir oyuncu bulunamadı"))?;
    let real_name = profile["name"].as_str().unwrap_or(name).to_string();

    let session: Value = net
        .json(&format!("https://sessionserver.mojang.com/session/minecraft/profile/{id}"))
        .await
        .context("skin bilgisi alınamadı")?;
    let encoded = session["properties"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["name"] == "textures")
        .and_then(|p| p["value"].as_str())
        .ok_or_else(|| anyhow!("Bu oyuncunun skini yok"))?;
    let textures: Value = serde_json::from_slice(&STANDARD.decode(encoded)?)?;

    let get = |url: &Value| url.as_str().map(|u| u.replacen("http://", "https://", 1));
    let official = |url: &str| reqwest::Url::parse(url).is_ok_and(|u| u.host_str() == Some("textures.minecraft.net"));

    let mut result = Fetched { skin: None, cape: None };
    if let Some(url) = get(&textures["textures"]["SKIN"]["url"]).filter(|u| official(u)) {
        let bytes = net.bytes(&url).await?;
        let slim = textures["textures"]["SKIN"]["metadata"]["model"] == "slim";
        result.skin = Some(add_texture(paths, &bytes, TextureKind::Skin, &real_name, slim)?);
    }
    if let Some(url) = get(&textures["textures"]["CAPE"]["url"]).filter(|u| official(u)) {
        let bytes = net.bytes(&url).await?;
        result.cape = Some(add_texture(paths, &bytes, TextureKind::Cape, &real_name, false)?);
    }
    if result.skin.is_none() {
        bail!("Bu oyuncunun özel bir skini yok");
    }
    Ok(result)
}

// ---- Skins from links ------------------------------------------------------

/// What a pasted name or link points at.
#[derive(Debug, PartialEq)]
pub enum SkinSource {
    Player(String),
    Texture { url: String, name: String },
}

fn is_player_name(s: &str) -> bool {
    (1..=16).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_hex(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn parse_skin_input(input: &str) -> Option<SkinSource> {
    let input = input.trim();
    if is_player_name(input) {
        return Some(SkinSource::Player(input.to_string()));
    }
    let full = if input.contains("://") { input.to_string() } else { format!("https://{input}") };
    let url = reqwest::Url::parse(&full).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_lowercase();
    let parts: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();

    if host == "namemc.com" || host.ends_with(".namemc.com") {
        match parts.as_slice() {
            // NameMC's texture host, reachable without its website.
            ["i", file] if host == "s.namemc.com" => {
                let id = file.strip_suffix(".png")?;
                return is_hex(id).then(|| SkinSource::Texture { url: format!("https://s.namemc.com/i/{id}.png"), name: format!("NameMC {}", &id[..id.len().min(6)]) });
            }
            ["skin", id] if is_hex(id) => {
                return Some(SkinSource::Texture { url: format!("https://s.namemc.com/i/{id}.png"), name: format!("NameMC {}", &id[..id.len().min(6)]) });
            }
            // `/profile/Notch.1`: the number only says which account shares the name.
            ["profile", name] => {
                let name = name.split('.').next()?;
                return is_player_name(name).then(|| SkinSource::Player(name.to_string()));
            }
            _ => return None,
        }
    }
    if host == "textures.minecraft.net" {
        let id = parts.last().filter(|p| is_hex(p))?;
        return Some(SkinSource::Texture { url: format!("https://textures.minecraft.net/texture/{id}"), name: "Minecraft".to_string() });
    }
    let file = parts.last()?;
    let stem = file.strip_suffix(".png").or_else(|| file.strip_suffix(".PNG"))?;
    Some(SkinSource::Texture { url: url.to_string(), name: stem.to_string() })
}

/// Slim skins leave the outer two columns of the arm empty.
pub fn detect_slim(bytes: &[u8]) -> bool {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
    let Ok(mut reader) = decoder.read_info() else { return false };
    let mut pixels = vec![0; reader.output_buffer_size()];
    let Ok(frame) = reader.next_frame(&mut pixels) else { return false };
    if (frame.width, frame.height) != (64, 64) {
        return false;
    }
    let (line, step) = (frame.line_size, frame.line_size / 64);
    let alpha = |x: usize, y: usize| pixels[y * line + x * step + step - 1];
    (20..32).all(|y| alpha(54, y) == 0 && alpha(55, y) == 0)
}

/// Stores a skin file obtained from anywhere, working out its arm model from the image.
pub fn add_skin_bytes(paths: &Paths, bytes: &[u8], name: &str) -> Result<LibraryItem> {
    add_texture(paths, bytes, TextureKind::Skin, name, detect_slim(bytes))
}

/// Handles whatever was typed or pasted: a player name, a NameMC page or a direct image link.
pub async fn fetch_from_input(net: &Net, paths: &Paths, input: &str) -> Result<Fetched> {
    match parse_skin_input(input).ok_or_else(|| anyhow!("Bu ad ya da link tanınmadı"))? {
        SkinSource::Player(name) => fetch_by_player(net, paths, &name).await,
        SkinSource::Texture { url, name } => {
            let bytes = net.bytes(&url).await.context("skin indirilemedi")?;
            Ok(Fetched { skin: Some(add_skin_bytes(paths, &bytes, &name)?), cape: None })
        }
    }
}

// ---- Agent -----------------------------------------------------------------

/// The cached agent if there is one, otherwise the latest release, verified by its checksum.
pub(crate) async fn ensure_agent(net: &Net, paths: &Paths) -> Result<PathBuf> {
    let dir = paths.meta().join("authlib-injector");
    tokio::fs::create_dir_all(&dir).await?;
    if let Some(existing) = std::fs::read_dir(&dir)?.flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "jar"))
    {
        return Ok(existing);
    }

    let info: Value = net.json(AGENT_INDEX).await.context("skin aracı bilgisi alınamadı")?;
    let url = info["download_url"].as_str().ok_or_else(|| anyhow!("skin aracı bilgisi bozuk"))?;
    let expected = info["checksums"]["sha256"].as_str().ok_or_else(|| anyhow!("skin aracı bilgisi bozuk"))?;
    if !url.starts_with("https://authlib-injector.yushi.moe/") {
        bail!("skin aracı beklenmeyen bir adresten geliyor");
    }

    let bytes = net.bytes(url).await.context("skin aracı indirilemedi")?;
    if !hex::encode(Sha256::digest(&bytes)).eq_ignore_ascii_case(expected) {
        bail!("skin aracının sağlaması tutmadı");
    }
    let version = info["version"].as_str().unwrap_or("latest");
    let target = dir.join(format!("authlib-injector-{version}.jar"));
    tokio::fs::write(&target, bytes).await?;
    Ok(target)
}

async fn signing_key(paths: &Paths) -> Result<RsaPrivateKey> {
    let file = paths.skins().join(".signing-key.pem");
    if let Ok(pem) = std::fs::read_to_string(&file) {
        if let Ok(key) = RsaPrivateKey::from_pkcs8_pem(&pem) {
            return Ok(key);
        }
    }
    let key = tokio::task::spawn_blocking(|| RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048)).await??;
    let pem = key.to_pkcs8_pem(LineEnding::LF)?;
    std::fs::create_dir_all(paths.skins())?;
    std::fs::write(file, pem.as_bytes())?;
    Ok(key)
}

// ---- Local texture server --------------------------------------------------

struct Served {
    uuid: String,
    name: String,
    skin: Option<String>,
    slim: bool,
    cape: Option<String>,
    textures: HashMap<String, Vec<u8>>,
    key: RsaPrivateKey,
    root_json: String,
    port: u16,
    log: Arc<dyn Fn(String) + Send + Sync>,
}

impl Served {
    fn profile(&self) -> Value {
        let base = format!("http://127.0.0.1:{}/textures", self.port);
        let mut textures = serde_json::Map::new();
        if let Some(hash) = &self.skin {
            let mut skin = json!({ "url": format!("{base}/{hash}") });
            if self.slim {
                skin["metadata"] = json!({ "model": "slim" });
            }
            textures.insert("SKIN".to_string(), skin);
        }
        if let Some(hash) = &self.cape {
            textures.insert("CAPE".to_string(), json!({ "url": format!("{base}/{hash}") }));
        }
        let payload = json!({
            "timestamp": crate::store::now_secs() * 1000,
            "profileId": self.uuid,
            "profileName": self.name,
            "textures": textures,
        });
        let value = STANDARD.encode(payload.to_string());
        let signature = SigningKey::<Sha1>::new(self.key.clone()).sign(value.as_bytes());
        json!({
            "id": self.uuid,
            "name": self.name,
            "properties": [{ "name": "textures", "value": value, "signature": STANDARD.encode(signature.to_vec()) }],
        })
    }
}

struct Reply {
    status: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
}

fn json_reply(body: String) -> Reply {
    Reply { status: "200 OK", content_type: "application/json", body: body.into_bytes() }
}

fn no_content() -> Reply {
    Reply { status: "204 No Content", content_type: "text/plain", body: Vec::new() }
}

fn route(s: &Served, method: &str, target: &str, body: &[u8]) -> Reply {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match (method, path) {
        ("GET", "/") => json_reply(s.root_json.clone()),
        ("GET", "/status") => json_reply("{}".to_string()),
        ("POST", "/api/profiles/minecraft") => {
            let names: Vec<String> = serde_json::from_slice(body).unwrap_or_default();
            let found: Vec<Value> = names.iter()
                .filter(|n| n.eq_ignore_ascii_case(&s.name))
                .map(|_| json!({ "id": s.uuid, "name": s.name }))
                .collect();
            json_reply(Value::Array(found).to_string())
        }
        ("POST", "/sessionserver/session/minecraft/join") => no_content(),
        ("GET", "/sessionserver/session/minecraft/hasJoined") => {
            if query.split('&').any(|p| p.eq_ignore_ascii_case(&format!("username={}", s.name))) {
                json_reply(s.profile().to_string())
            } else {
                no_content()
            }
        }
        ("GET", p) if p.starts_with("/sessionserver/session/minecraft/profile/") => {
            if p.rsplit('/').next() == Some(s.uuid.as_str()) {
                (s.log)("[Keykus] Skin bilgisi oyuna verildi".to_string());
                json_reply(s.profile().to_string())
            } else {
                no_content()
            }
        }
        ("GET", p) if p.starts_with("/textures/") => {
            let hash = p.rsplit('/').next().unwrap_or("");
            match s.textures.get(hash) {
                Some(bytes) => {
                    (s.log)("[Keykus] Skin dokusu oyuna gönderildi".to_string());
                    Reply { status: "200 OK", content_type: "image/png", body: bytes.clone() }
                }
                None => Reply { status: "404 Not Found", content_type: "text/plain", body: Vec::new() },
            }
        }
        _ => Reply { status: "404 Not Found", content_type: "text/plain", body: Vec::new() },
    }
}

async fn handle(mut stream: TcpStream, served: Arc<Served>) -> Result<()> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..n]);
        if let Some(i) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buffer.len() > 64 * 1024 {
            return Ok(());
        }
    };

    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let mut lines = head.lines();
    let mut request = lines.next().unwrap_or("").split_whitespace();
    let (method, target) = (request.next().unwrap_or("").to_string(), request.next().unwrap_or("").to_string());
    let length: usize = lines
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length").then(|| v.trim().parse().ok())?
        })
        .unwrap_or(0)
        .min(1024 * 1024);

    while buffer.len() < header_end + length {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..n]);
    }
    let end = buffer.len().min(header_end + length);
    let reply = route(&served, &method, &target, &buffer[header_end..end]);

    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reply.status, reply.content_type, reply.body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&reply.body).await?;
    stream.shutdown().await?;
    Ok(())
}

/// Serves one player's textures for the length of a game session; dropping it stops the server.
pub struct SkinSession {
    pub jvm_args: Vec<String>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for SkinSession {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn root_metadata(public_pem: &str) -> String {
    json!({
        "meta": {
            "serverName": "Keykus Launcher",
            "implementationName": "Keykus Launcher",
            "implementationVersion": env!("CARGO_PKG_VERSION"),
            "feature.non_email_login": true,
        },
        "skinDomains": ["127.0.0.1", "localhost"],
        "signaturePublickey": public_pem,
    })
    .to_string()
}

fn read_texture(paths: &Paths, hash: &Option<String>, out: &mut HashMap<String, Vec<u8>>) -> Option<String> {
    let hash = hash.as_ref()?;
    let bytes = std::fs::read(texture_path(paths, hash)?).ok()?;
    out.insert(hash.clone(), bytes);
    Some(hash.clone())
}

/// Starts the local server for this account, or returns `None` if it has no skin or cape.
pub async fn start(
    net: &Net,
    paths: &Paths,
    account: &Account,
    log: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<Option<SkinSession>> {
    let mut textures = HashMap::new();
    let skin = read_texture(paths, &account.skin, &mut textures);
    let cape = read_texture(paths, &account.cape, &mut textures);
    if skin.is_none() && cape.is_none() {
        return Ok(None);
    }

    let agent = ensure_agent(net, paths).await?;
    let key = signing_key(paths).await?;
    let public_pem = RsaPublicKey::from(&key).to_public_key_pem(LineEnding::LF)?;
    let root_json = root_metadata(&public_pem);

    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let served = Arc::new(Served {
        uuid: account.uuid.clone(),
        name: account.name.clone(),
        skin,
        slim: account.slim,
        cape,
        textures,
        key,
        root_json: root_json.clone(),
        port,
        log,
    });

    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let served = served.clone();
            tokio::spawn(async move {
                let _ = handle(stream, served).await;
            });
        }
    });

    let jvm_args = vec![
        format!("-javaagent:{}=http://127.0.0.1:{port}", path_text(&agent)),
        format!("-Dauthlibinjector.yggdrasil.prefetched={}", STANDARD.encode(root_json)),
        "-Dauthlibinjector.noShowServerName".to_string(),
    ];
    Ok(Some(SkinSession { jvm_args, task }))
}

fn path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend_from_slice(&width.to_be_bytes());
        b.extend_from_slice(&height.to_be_bytes());
        b.extend_from_slice(&[0; 16]);
        b
    }

    fn test_key() -> RsaPrivateKey {
        // Small key: only the format is under test, and 2048-bit generation is slow in debug.
        RsaPrivateKey::new(&mut rand::rngs::OsRng, 1024).unwrap()
    }

    fn served(key: RsaPrivateKey) -> Served {
        Served {
            uuid: "abc".into(),
            name: "Keykus".into(),
            skin: Some("h1".into()),
            slim: true,
            cape: None,
            textures: HashMap::from([("h1".to_string(), vec![1, 2, 3])]),
            key,
            root_json: "{\"meta\":{}}".into(),
            port: 1234,
            log: Arc::new(|_| {}),
        }
    }

    fn texture(url: &str, name: &str) -> Option<SkinSource> {
        Some(SkinSource::Texture { url: url.into(), name: name.into() })
    }

    #[test]
    fn pasted_inputs_are_understood() {
        let player = |n: &str| Some(SkinSource::Player(n.into()));
        assert_eq!(parse_skin_input(" Notch "), player("Notch"));
        assert_eq!(parse_skin_input("https://namemc.com/profile/Notch.1"), player("Notch"));
        assert_eq!(parse_skin_input("namemc.com/profile/jeb_"), player("jeb_"));
        assert_eq!(
            parse_skin_input("https://namemc.com/skin/12b92a9206470fe2"),
            texture("https://s.namemc.com/i/12b92a9206470fe2.png", "NameMC 12b92a")
        );
        assert_eq!(
            parse_skin_input("https://s.namemc.com/i/12b92a9206470fe2.png"),
            texture("https://s.namemc.com/i/12b92a9206470fe2.png", "NameMC 12b92a")
        );
        assert_eq!(
            parse_skin_input("http://textures.minecraft.net/texture/abc123"),
            texture("https://textures.minecraft.net/texture/abc123", "Minecraft")
        );
        assert_eq!(parse_skin_input("https://example.com/a/cool.png"), texture("https://example.com/a/cool.png", "cool"));
        assert_eq!(parse_skin_input("https://example.com/page"), None);
        assert_eq!(parse_skin_input("https://namemc.com/minecraft-skins"), None);
        assert_eq!(parse_skin_input("file:///C:/a.png"), None);
    }

    fn encode(pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, 64, 64);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(pixels).unwrap();
        }
        out
    }

    #[test]
    fn arm_model_is_detected_from_the_image() {
        let mut image = vec![255u8; 64 * 64 * 4];
        assert!(!detect_slim(&encode(&image)));
        for y in 20..32 {
            for x in 54..56 {
                image[(y * 64 + x) * 4 + 3] = 0;
            }
        }
        assert!(detect_slim(&encode(&image)));
    }

    #[test]
    fn skin_sizes_are_enforced() {
        assert!(validate(&png(64, 64), TextureKind::Skin).is_ok());
        assert!(validate(&png(64, 32), TextureKind::Skin).is_ok());
        assert!(validate(&png(128, 128), TextureKind::Skin).is_err());
        assert!(validate(b"not a png, definitely not one", TextureKind::Skin).is_err());
        assert!(validate(&png(64, 32), TextureKind::Cape).is_ok());
    }

    #[test]
    fn profile_is_signed_and_points_at_the_local_server() {
        use rsa::pkcs1v15::VerifyingKey;
        use rsa::signature::Verifier;

        let key = test_key();
        let public = RsaPublicKey::from(&key);
        let s = served(key);
        let reply = route(&s, "GET", "/sessionserver/session/minecraft/profile/abc?unsigned=false", b"");
        assert_eq!(reply.status, "200 OK");

        let profile: Value = serde_json::from_slice(&reply.body).unwrap();
        let property = &profile["properties"][0];
        let value = property["value"].as_str().unwrap();
        let signature = STANDARD.decode(property["signature"].as_str().unwrap()).unwrap();
        VerifyingKey::<Sha1>::new(public)
            .verify(value.as_bytes(), &signature.as_slice().try_into().unwrap())
            .expect("signature must verify");

        let payload: Value = serde_json::from_slice(&STANDARD.decode(value).unwrap()).unwrap();
        assert_eq!(payload["textures"]["SKIN"]["url"], "http://127.0.0.1:1234/textures/h1");
        assert_eq!(payload["textures"]["SKIN"]["metadata"]["model"], "slim");
        assert_eq!(payload["profileName"], "Keykus");
    }

    #[test]
    fn routes_answer_like_the_spec() {
        let s = served(test_key());
        assert_eq!(route(&s, "GET", "/sessionserver/session/minecraft/profile/other", b"").status, "204 No Content");
        assert_eq!(route(&s, "POST", "/sessionserver/session/minecraft/join", b"{}").status, "204 No Content");
        assert_eq!(route(&s, "GET", "/textures/h1", b"").body, vec![1, 2, 3]);
        assert_eq!(route(&s, "GET", "/textures/nope", b"").status, "404 Not Found");

        let names = route(&s, "POST", "/api/profiles/minecraft", br#"["keykus","other"]"#);
        let list: Vec<Value> = serde_json::from_slice(&names.body).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["id"], "abc");
    }

    #[test]
    fn library_rejects_bad_hashes() {
        let paths = Paths { root: "R".into() };
        assert!(texture_path(&paths, "../../secret").is_none());
        assert!(texture_path(&paths, &"a".repeat(64)).is_some());
    }

    #[test]
    fn root_metadata_has_the_public_key() {
        let root: Value = serde_json::from_str(&root_metadata("-----BEGIN PUBLIC KEY-----\nx\n-----END PUBLIC KEY-----\n")).unwrap();
        assert!(root["signaturePublickey"].as_str().unwrap().starts_with("-----BEGIN PUBLIC KEY-----"));
        assert_eq!(root["skinDomains"][0], "127.0.0.1");
    }
}
