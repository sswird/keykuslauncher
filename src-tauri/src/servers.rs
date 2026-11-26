//! The in-game server list (`servers.dat`) and the status ping.

use anyhow::{anyhow, bail, Context, Result};
use fastnbt::Value;
use serde::Serialize;
use serde_json::Value as Json;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub name: String,
    pub address: String,
    pub icon: Option<String>,
    /// The server's own resource pack: `None` asks in game, otherwise always accept or always refuse.
    pub textures: Option<bool>,
}

fn load(path: &Path) -> Vec<HashMap<String, Value>> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let Ok(Value::Compound(mut root)) = fastnbt::from_bytes::<Value>(&bytes) else {
        return Vec::new();
    };
    match root.remove("servers") {
        Some(Value::List(list)) => list
            .into_iter()
            .filter_map(|v| match v {
                Value::Compound(c) => Some(c),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn store(path: &Path, servers: Vec<HashMap<String, Value>>) -> Result<()> {
    let list = servers.into_iter().map(Value::Compound).collect();
    let root = Value::Compound(HashMap::from([("servers".to_string(), Value::List(list))]));
    std::fs::write(path, fastnbt::to_bytes(&root)?)?;
    Ok(())
}

fn text(c: &HashMap<String, Value>, key: &str) -> Option<String> {
    match c.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

pub fn list(path: &Path) -> Vec<Server> {
    load(path)
        .iter()
        .filter_map(|c| {
            Some(Server {
                name: text(c, "name").unwrap_or_default(),
                address: text(c, "ip")?,
                icon: text(c, "icon"),
                textures: match c.get("acceptTextures") {
                    Some(Value::Byte(b)) => Some(*b != 0),
                    _ => None,
                },
            })
        })
        .collect()
}

fn valid_address(address: &str) -> bool {
    !address.is_empty()
        && address.len() <= 255
        && !address.contains(char::is_whitespace)
}

pub fn add(path: &Path, name: &str, address: &str) -> Result<()> {
    let address = address.trim();
    if !valid_address(address) {
        bail!("Geçersiz sunucu adresi");
    }
    let mut servers = load(path);
    if servers.iter().any(|c| text(c, "ip").as_deref() == Some(address)) {
        bail!("Bu sunucu zaten listede");
    }
    let name = if name.trim().is_empty() { address } else { name.trim() };
    servers.push(HashMap::from([
        ("name".to_string(), Value::String(name.to_string())),
        ("ip".to_string(), Value::String(address.to_string())),
    ]));
    store(path, servers)
}

/// Edits an entry in place; its icon and anything else the game stored stay.
pub fn update(path: &Path, old_address: &str, name: &str, address: &str, textures: Option<bool>) -> Result<()> {
    let address = address.trim();
    if !valid_address(address) {
        bail!("Geçersiz sunucu adresi");
    }
    let mut servers = load(path);
    if address != old_address && servers.iter().any(|c| text(c, "ip").as_deref() == Some(address)) {
        bail!("Bu sunucu zaten listede");
    }
    let entry = servers
        .iter_mut()
        .find(|c| text(c, "ip").as_deref() == Some(old_address))
        .ok_or_else(|| anyhow!("Sunucu listede yok"))?;
    let name = if name.trim().is_empty() { address } else { name.trim() };
    entry.insert("name".to_string(), Value::String(name.to_string()));
    if address != old_address {
        // A new address means the old picture belongs to someone else.
        entry.remove("icon");
    }
    entry.insert("ip".to_string(), Value::String(address.to_string()));
    match textures {
        Some(on) => {
            entry.insert("acceptTextures".to_string(), Value::Byte(i8::from(on)));
        }
        None => {
            entry.remove("acceptTextures");
        }
    }
    store(path, servers)
}

/// Moves an entry to `index` in the list the game shows.
pub fn move_to(path: &Path, address: &str, index: usize) -> Result<()> {
    let mut servers = load(path);
    let from = servers
        .iter()
        .position(|c| text(c, "ip").as_deref() == Some(address))
        .ok_or_else(|| anyhow!("Sunucu listede yok"))?;
    let entry = servers.remove(from);
    servers.insert(index.min(servers.len()), entry);
    store(path, servers)
}

pub fn remove(path: &Path, address: &str) -> Result<()> {
    let mut servers = load(path);
    servers.retain(|c| text(c, "ip").as_deref() != Some(address));
    store(path, servers)
}

// ---- Ping ------------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub online: i64,
    pub max: i64,
    pub motd: String,
    pub version: String,
    pub latency_ms: u64,
    pub favicon: Option<String>,
}

const TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_PORT: u16 = 25565;
const MAX_PACKET: i32 = 1 << 21;

fn write_varint(out: &mut Vec<u8>, value: i32) {
    let mut v = value as u32;
    loop {
        if v & !0x7f == 0 {
            out.push(v as u8);
            return;
        }
        out.push((v & 0x7f) as u8 | 0x80);
        v >>= 7;
    }
}

async fn read_varint(stream: &mut TcpStream) -> Result<i32> {
    let mut value = 0u32;
    for shift in (0..35).step_by(7) {
        let byte = stream.read_u8().await?;
        value |= ((byte & 0x7f) as u32) << shift;
        if byte & 0x80 == 0 {
            return Ok(value as i32);
        }
    }
    bail!("geçersiz sunucu yanıtı")
}

fn framed(payload: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(payload.len() + 5);
    write_varint(&mut packet, payload.len() as i32);
    packet.extend_from_slice(payload);
    packet
}

fn handshake(host: &str, port: u16) -> Vec<u8> {
    let mut p = Vec::new();
    write_varint(&mut p, 0); // packet id
    write_varint(&mut p, -1); // protocol: "whatever you speak"
    write_varint(&mut p, host.len() as i32);
    p.extend_from_slice(host.as_bytes());
    p.extend_from_slice(&port.to_be_bytes());
    write_varint(&mut p, 1); // next state: status
    framed(&p)
}

/// Splits `host[:port]`, including bracketed IPv6.
fn split_address(address: &str) -> (String, Option<u16>) {
    if let Some(rest) = address.strip_prefix('[') {
        if let Some((host, tail)) = rest.split_once(']') {
            return (host.to_string(), tail.strip_prefix(':').and_then(|p| p.parse().ok()));
        }
    }
    match address.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => match port.parse() {
            Ok(p) => (host.to_string(), Some(p)),
            Err(_) => (address.to_string(), None),
        },
        _ => (address.to_string(), None),
    }
}

/// Servers commonly hide behind an SRV record instead of a port.
fn srv_lookup(host: &str) -> Option<(String, u16)> {
    use windows_sys::Win32::NetworkManagement::Dns::{
        DnsFree, DnsFreeRecordList, DnsQuery_W, DNS_QUERY_STANDARD, DNS_RECORDA, DNS_RECORDW, DNS_TYPE_SRV,
    };

    let name: Vec<u16> = format!("_minecraft._tcp.{host}").encode_utf16().chain(Some(0)).collect();
    let mut head: *mut DNS_RECORDW = std::ptr::null_mut();
    // SAFETY: `name` is NUL-terminated and outlives the call; `head` is only read on success
    // and is released exactly once with the matching free type.
    unsafe {
        let status = DnsQuery_W(
            name.as_ptr(),
            DNS_TYPE_SRV,
            DNS_QUERY_STANDARD,
            std::ptr::null_mut(),
            // The binding declares the ANSI record type; the W function really fills in W records.
            &mut head as *mut *mut DNS_RECORDW as *mut *mut DNS_RECORDA,
            std::ptr::null_mut(),
        );
        if status != 0 || head.is_null() {
            return None;
        }
        let mut found = None;
        let mut record = head;
        while !record.is_null() {
            if (*record).wType == DNS_TYPE_SRV {
                let srv = (*record).Data.SRV;
                let mut len = 0;
                while *srv.pNameTarget.add(len) != 0 {
                    len += 1;
                }
                let target = String::from_utf16_lossy(std::slice::from_raw_parts(srv.pNameTarget, len));
                found = Some((target, srv.wPort));
                break;
            }
            record = (*record).pNext;
        }
        DnsFree(head as *const _, DnsFreeRecordList);
        found
    }
}

fn flatten_chat(v: &Json, out: &mut String) {
    match v {
        Json::String(s) => out.push_str(s),
        Json::Array(list) => list.iter().for_each(|x| flatten_chat(x, out)),
        Json::Object(map) => {
            if let Some(t) = map.get("text") {
                flatten_chat(t, out);
            }
            if let Some(extra) = map.get("extra") {
                flatten_chat(extra, out);
            }
        }
        _ => {}
    }
}

/// MOTDs carry `§x` colour codes; the launcher shows plain text.
fn strip_formatting(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '§' {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_status(json: &Json, latency_ms: u64) -> Status {
    let mut motd = String::new();
    flatten_chat(&json["description"], &mut motd);
    Status {
        online: json["players"]["online"].as_i64().unwrap_or(0),
        max: json["players"]["max"].as_i64().unwrap_or(0),
        motd: strip_formatting(&motd),
        version: strip_formatting(json["version"]["name"].as_str().unwrap_or("")),
        latency_ms,
        favicon: json["favicon"].as_str().filter(|f| f.starts_with("data:image/png;base64,")).map(str::to_string),
    }
}

async fn query(host: &str, port: u16, handshake_host: &str, handshake_port: u16) -> Result<Status> {
    let mut stream = TcpStream::connect((host, port)).await.context("sunucuya bağlanılamadı")?;
    stream.write_all(&handshake(handshake_host, handshake_port)).await?;
    let started = Instant::now();
    stream.write_all(&framed(&[0])).await?;

    let length = read_varint(&mut stream).await?;
    if !(1..=MAX_PACKET).contains(&length) {
        bail!("geçersiz sunucu yanıtı");
    }
    let mut body = vec![0u8; length as usize];
    stream.read_exact(&mut body).await?;
    let latency_ms = started.elapsed().as_millis() as u64;

    // Body: varint packet id, varint string length, UTF-8 JSON.
    let mut pos = 0;
    let mut varint = || -> Result<i32> {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let byte = *body.get(pos).ok_or_else(|| anyhow!("geçersiz sunucu yanıtı"))?;
            pos += 1;
            value |= ((byte & 0x7f) as u32) << shift;
            if byte & 0x80 == 0 {
                return Ok(value as i32);
            }
        }
        bail!("geçersiz sunucu yanıtı")
    };
    varint()?;
    let text_len = varint()? as usize;
    let json_bytes = body.get(pos..pos + text_len).ok_or_else(|| anyhow!("geçersiz sunucu yanıtı"))?;
    let json: Json = serde_json::from_slice(json_bytes)?;
    Ok(parse_status(&json, latency_ms))
}

pub async fn ping(address: &str) -> Result<Status> {
    let (host, port) = split_address(address.trim());
    let srv = match port {
        Some(_) => None,
        None => {
            let h = host.clone();
            tokio::task::spawn_blocking(move || srv_lookup(&h)).await.ok().flatten()
        }
    };
    let (target, target_port) = srv.unwrap_or_else(|| (host.clone(), port.unwrap_or(DEFAULT_PORT)));
    tokio::time::timeout(TIMEOUT, query(&target, target_port, &host, port.unwrap_or(DEFAULT_PORT)))
        .await
        .map_err(|_| anyhow!("sunucu yanıt vermedi"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_can_be_edited_and_reordered() {
        let dir = std::env::temp_dir().join(format!("keykus-srv-{}", crate::store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("servers.dat");
        add(&path, "A", "a.example.com").unwrap();
        add(&path, "B", "b.example.com").unwrap();
        add(&path, "C", "c.example.com:25570").unwrap();

        update(&path, "b.example.com", "Bee", "b2.example.com", Some(true)).unwrap();
        let after = list(&path);
        assert_eq!(after[1].name, "Bee");
        assert_eq!(after[1].address, "b2.example.com");
        assert_eq!(after[1].textures, Some(true));
        assert!(update(&path, "b2.example.com", "x", "a.example.com", None).is_err());
        assert!(update(&path, "nope", "x", "y", None).is_err());

        move_to(&path, "c.example.com:25570", 0).unwrap();
        let order: Vec<String> = list(&path).into_iter().map(|s| s.name).collect();
        assert_eq!(order, ["C", "A", "Bee"]);
        move_to(&path, "c.example.com:25570", 99).unwrap();
        let order: Vec<String> = list(&path).into_iter().map(|s| s.name).collect();
        assert_eq!(order, ["A", "Bee", "C"]);

        update(&path, "b2.example.com", "Bee", "b2.example.com", None).unwrap();
        assert_eq!(list(&path)[1].textures, None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn temp_file() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("keykus-servers-{}.dat", crate::store::new_id()))
    }

    #[test]
    fn list_add_remove_round_trip() {
        let path = temp_file();
        assert!(list(&path).is_empty());
        add(&path, "Köy", "play.example.com").unwrap();
        add(&path, "", "1.2.3.4:25566").unwrap();
        assert!(add(&path, "x", "play.example.com").is_err());
        let servers = list(&path);
        assert_eq!(servers[0], Server { name: "Köy".into(), address: "play.example.com".into(), icon: None, textures: None });
        assert_eq!(servers[1].name, "1.2.3.4:25566");
        remove(&path, "play.example.com").unwrap();
        assert_eq!(list(&path).len(), 1);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn unknown_fields_survive_an_edit() {
        let path = temp_file();
        let existing = HashMap::from([
            ("name".to_string(), Value::String("A".into())),
            ("ip".to_string(), Value::String("a.example".into())),
            ("acceptTextures".to_string(), Value::Byte(1)),
        ]);
        store(&path, vec![existing]).unwrap();
        add(&path, "B", "b.example").unwrap();
        assert_eq!(load(&path)[0].get("acceptTextures"), Some(&Value::Byte(1)));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn varints_match_the_protocol() {
        let encode = |v| {
            let mut out = Vec::new();
            write_varint(&mut out, v);
            out
        };
        assert_eq!(encode(0), vec![0]);
        assert_eq!(encode(127), vec![0x7f]);
        assert_eq!(encode(128), vec![0x80, 0x01]);
        assert_eq!(encode(25565), vec![0xdd, 0xc7, 0x01]);
        assert_eq!(encode(-1), vec![0xff, 0xff, 0xff, 0xff, 0x0f]);
    }

    #[test]
    fn addresses_are_split() {
        assert_eq!(split_address("a.b"), ("a.b".to_string(), None));
        assert_eq!(split_address("a.b:1234"), ("a.b".to_string(), Some(1234)));
        assert_eq!(split_address("[::1]:25566"), ("::1".to_string(), Some(25566)));
        assert_eq!(split_address("::1"), ("::1".to_string(), None));
    }

    #[test]
    fn status_json_is_flattened() {
        let json = serde_json::json!({
            "description": { "text": "§aMerhaba ", "extra": [{ "text": "§bDünya" }, "!"] },
            "players": { "online": 3, "max": 20 },
            "version": { "name": "§c1.21.1" },
            "favicon": "data:image/png;base64,AAAA",
        });
        let s = parse_status(&json, 42);
        assert_eq!(s.motd, "Merhaba Dünya!");
        assert_eq!((s.online, s.max, s.latency_ms), (3, 20, 42));
        assert_eq!(s.version, "1.21.1");
        assert!(s.favicon.is_some());
    }
}
