//! Signing in with real accounts: Microsoft, and Yggdrasil-compatible services such as Ely.by.
//!
//! Passwords are exchanged for a token and forgotten. Tokens live in a vault encrypted for this
//! Windows user, so they never appear in `launcher.json`, reach the web page, or travel along
//! when the portable folder is shared.

use crate::game::SessionAuth;
use crate::net::Net;
use crate::paths::Paths;
use crate::skins::{self, LibraryItem, TextureKind};
use crate::store::{new_id, now_secs, Account, AccountKind};
use anyhow::{anyhow, bail, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

// ---- Vault ------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    pub expires_at: u64,
    pub client: String,
    pub xuid: String,
}

static VAULT: Mutex<()> = Mutex::new(());

fn vault_file(paths: &Paths) -> PathBuf {
    paths.meta().join("accounts.vault")
}

/// Windows DPAPI: only this user on this PC can undo it.
fn crypt(input: &[u8], protect: bool) -> Option<Vec<u8>> {
    let data = CRYPT_INTEGER_BLOB { cbData: input.len() as u32, pbData: input.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: `data` outlives the call, and `out` is a buffer the API allocates and we free below.
    let ok = unsafe {
        if protect {
            CryptProtectData(&data, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&data, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
    };
    if ok == 0 {
        return None;
    }
    // SAFETY: on success the API returned `cbData` valid bytes at `pbData`.
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    // SAFETY: the buffer came from the API's LocalAlloc and is not used after this.
    unsafe { LocalFree(out.pbData as _) };
    Some(bytes)
}

/// A vault that can't be opened (the folder moved to another PC) reads as empty.
fn read_vault(paths: &Paths) -> HashMap<String, Tokens> {
    std::fs::read(vault_file(paths))
        .ok()
        .and_then(|bytes| crypt(&bytes, false))
        .and_then(|plain| serde_json::from_slice(&plain).ok())
        .unwrap_or_default()
}

fn write_vault(paths: &Paths, vault: &HashMap<String, Tokens>) -> Result<()> {
    let sealed = crypt(&serde_json::to_vec(vault)?, true).ok_or_else(|| anyhow!("oturum bilgisi şifrelenemedi"))?;
    std::fs::create_dir_all(paths.meta())?;
    std::fs::write(vault_file(paths), sealed)?;
    Ok(())
}

pub fn tokens(paths: &Paths, id: &str) -> Option<Tokens> {
    let _guard = VAULT.lock().unwrap();
    read_vault(paths).remove(id)
}

pub fn store_tokens(paths: &Paths, id: &str, tokens: Tokens) -> Result<()> {
    let _guard = VAULT.lock().unwrap();
    let mut vault = read_vault(paths);
    vault.insert(id.to_string(), tokens);
    write_vault(paths, &vault)
}

pub fn forget(paths: &Paths, id: &str) -> Result<()> {
    let _guard = VAULT.lock().unwrap();
    let mut vault = read_vault(paths);
    if vault.remove(id).is_some() {
        write_vault(paths, &vault)?;
    }
    Ok(())
}

// ---- Result of a sign-in ------------------------------------------------------

pub struct Signed {
    pub tokens: Tokens,
    pub uuid: String,
    pub name: String,
    pub skin_url: Option<String>,
    pub slim: bool,
    pub cape_url: Option<String>,
}

/// Copies the account's look so the launcher can show it; a failure here costs only the picture.
pub async fn fetch_textures(net: &Net, paths: &Paths, signed: &Signed) -> (Option<LibraryItem>, Option<LibraryItem>) {
    let get = |url: Option<String>, kind: TextureKind, slim: bool| async move {
        let bytes = net.bytes(&url?).await.ok()?;
        skins::add_texture(paths, &bytes, kind, &signed.name, slim).ok()
    };
    (get(signed.skin_url.clone(), TextureKind::Skin, signed.slim).await, get(signed.cape_url.clone(), TextureKind::Cape, false).await)
}

// ---- Microsoft ----------------------------------------------------------------

pub struct Endpoints {
    pub login: String,
    pub xbox: String,
    pub xsts: String,
    pub minecraft: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            login: "https://login.microsoftonline.com/consumers/oauth2/v2.0".to_string(),
            xbox: "https://user.auth.xboxlive.com/user/authenticate".to_string(),
            xsts: "https://xsts.auth.xboxlive.com/xsts/authorize".to_string(),
            minecraft: "https://api.minecraftservices.com".to_string(),
        }
    }
}

const MS_SCOPE: &str = "XboxLive.signin offline_access";
const REFRESH_MARGIN_SECS: u64 = 120;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCode {
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    #[serde(skip)]
    device_code: String,
    #[serde(skip)]
    interval: u64,
}

pub async fn device_start(net: &Net, ep: &Endpoints, client: &str) -> Result<DeviceCode> {
    let (status, body) = net.post_form_status(&format!("{}/devicecode", ep.login), &[("client_id", client), ("scope", MS_SCOPE)]).await?;
    if status != 200 {
        bail!("Microsoft girişi başlatılamadı, uygulama kimliğini kontrol et");
    }
    let text = |k: &str| body[k].as_str().unwrap_or("").to_string();
    Ok(DeviceCode {
        user_code: text("user_code"),
        verification_uri: text("verification_uri"),
        expires_in: body["expires_in"].as_u64().unwrap_or(900),
        device_code: text("device_code"),
        interval: body["interval"].as_u64().unwrap_or(5),
    })
}

fn microsoft_pair(body: &Value) -> (String, String) {
    let text = |k: &str| body[k].as_str().unwrap_or("").to_string();
    (text("access_token"), text("refresh_token"))
}

/// Waits for the player to enter the code in their browser, then finishes the sign-in.
pub async fn device_wait(net: &Net, ep: &Endpoints, client: &str, code: &DeviceCode) -> Result<Signed> {
    let deadline = now_secs() + code.expires_in;
    let mut wait = code.interval;
    let url = format!("{}/token", ep.login);
    let form = [
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ("client_id", client),
        ("device_code", code.device_code.as_str()),
    ];
    loop {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        if now_secs() > deadline {
            bail!("Kodun süresi doldu, yeniden dene");
        }
        let (status, body) = net.post_form_status(&url, &form).await?;
        if status == 200 {
            let (access, refresh) = microsoft_pair(&body);
            return minecraft_login(net, ep, &access, refresh).await;
        }
        match body["error"].as_str().unwrap_or("") {
            "authorization_pending" => {}
            "slow_down" => wait += 5,
            "authorization_declined" => bail!("Giriş reddedildi"),
            "expired_token" => bail!("Kodun süresi doldu, yeniden dene"),
            other => bail!("Microsoft girişi başarısız: {other}"),
        }
    }
}

fn xsts_problem(code: u64) -> &'static str {
    match code {
        2148916233 => "Bu Microsoft hesabının Xbox profili yok. minecraft.net'e bir kez giriş yapıp tekrar dene.",
        2148916235 => "Xbox Live bu ülkede kullanılamıyor.",
        2148916236 | 2148916237 => "Bu hesap için yetişkin doğrulaması gerekiyor.",
        2148916238 => "18 yaşından küçük hesapların bir Microsoft ailesine eklenmesi gerekiyor.",
        _ => "Xbox girişi başarısız oldu.",
    }
}

/// Microsoft token to Xbox to XSTS to Minecraft, then the player's profile.
async fn minecraft_login(net: &Net, ep: &Endpoints, microsoft: &str, refresh: String) -> Result<Signed> {
    let rps = json!({
        "Properties": { "AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("d={microsoft}") },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT",
    });
    let (status, xbox) = net.post_json_status(&ep.xbox, &rps).await?;
    if status != 200 {
        bail!("Xbox girişi başarısız oldu.");
    }
    let token = xbox["Token"].as_str().ok_or_else(|| anyhow!("Xbox yanıtı bozuk"))?;

    let request = json!({
        "Properties": { "SandboxId": "RETAIL", "UserTokens": [token] },
        "RelyingParty": "rp://api.minecraftservices.com/",
        "TokenType": "JWT",
    });
    let (status, xsts) = net.post_json_status(&ep.xsts, &request).await?;
    if status != 200 {
        bail!("{}", xsts_problem(xsts["XErr"].as_u64().unwrap_or(0)));
    }
    let uhs = xsts["DisplayClaims"]["xui"][0]["uhs"].as_str().ok_or_else(|| anyhow!("Xbox yanıtı bozuk"))?;
    let xsts_token = xsts["Token"].as_str().ok_or_else(|| anyhow!("Xbox yanıtı bozuk"))?;

    let identity = json!({ "identityToken": format!("XBL3.0 x={uhs};{xsts_token}") });
    let (status, login) = net.post_json_status(&format!("{}/authentication/login_with_xbox", ep.minecraft), &identity).await?;
    if status == 403 {
        bail!("Bu uygulama kimliği Mojang tarafından henüz onaylanmamış.");
    }
    if status != 200 {
        bail!("Minecraft girişi başarısız oldu (kod {status}).");
    }
    let access = login["access_token"].as_str().ok_or_else(|| anyhow!("Minecraft yanıtı bozuk"))?.to_string();
    let expires = login["expires_in"].as_u64().unwrap_or(86400);

    let (status, profile) = net.get_bearer_status(&format!("{}/minecraft/profile", ep.minecraft), &access).await?;
    if status == 404 {
        bail!("Bu Microsoft hesabında Minecraft yok.");
    }
    if status != 200 {
        bail!("Minecraft profili alınamadı (kod {status}).");
    }
    let active = |list: &str| profile[list].as_array().into_iter().flatten().find(|i| i["state"] == "ACTIVE").cloned();
    let skin = active("skins");
    Ok(Signed {
        tokens: Tokens { access, refresh, expires_at: now_secs() + expires, client: String::new(), xuid: uhs.to_string() },
        uuid: profile["id"].as_str().ok_or_else(|| anyhow!("Minecraft yanıtı bozuk"))?.to_string(),
        name: profile["name"].as_str().ok_or_else(|| anyhow!("Minecraft yanıtı bozuk"))?.to_string(),
        slim: skin.as_ref().is_some_and(|s| s["variant"].as_str().is_some_and(|v| v.eq_ignore_ascii_case("slim"))),
        skin_url: skin.and_then(|s| s["url"].as_str().map(str::to_string)),
        cape_url: active("capes").and_then(|c| c["url"].as_str().map(str::to_string)),
    })
}

async fn microsoft_refresh(net: &Net, ep: &Endpoints, client: &str, tokens: &Tokens) -> Result<Signed> {
    let form = [("grant_type", "refresh_token"), ("client_id", client), ("refresh_token", tokens.refresh.as_str()), ("scope", MS_SCOPE)];
    let (status, body) = net.post_form_status(&format!("{}/token", ep.login), &form).await?;
    if status != 200 {
        bail!("Microsoft oturumunun süresi doldu, hesabı yeniden ekle");
    }
    let (access, refresh) = microsoft_pair(&body);
    minecraft_login(net, ep, &access, refresh).await
}

// ---- Yggdrasil services (Ely.by, LittleSkin, your own) -------------------------

/// A password is about to be sent there, so plain HTTP is only allowed on this PC.
pub fn usable_service(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| match u.scheme() {
        "https" => true,
        "http" => matches!(u.host_str(), Some("localhost" | "127.0.0.1")),
        _ => false,
    })
}

/// Confirms the address really is an authlib-injector service and returns its display name.
pub async fn check_service(net: &Net, api: &str) -> Result<String> {
    if !usable_service(api) {
        bail!("Sunucu adresi https:// ile başlamalı");
    }
    let meta: Value = net.json(api).await.map_err(|_| anyhow!("Bu adreste bir giriş sunucusu bulunamadı"))?;
    if !meta["meta"].is_object() {
        bail!("Bu adreste bir giriş sunucusu bulunamadı");
    }
    let host = reqwest::Url::parse(api).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    Ok(meta["meta"]["serverName"].as_str().map_or(host, str::to_string))
}

fn service_error(body: &Value) -> String {
    let message = body["errorMessage"].as_str().unwrap_or("");
    if message.to_lowercase().contains("invalid credentials") || body["error"] == "ForbiddenOperationException" && message.is_empty() {
        "Kullanıcı adı ya da şifre yanlış".to_string()
    } else if message.is_empty() {
        "Giriş başarısız oldu".to_string()
    } else {
        message.to_string()
    }
}

async fn service_textures(net: &Net, api: &str, uuid: &str) -> (Option<String>, bool, Option<String>) {
    let read = async {
        let profile: Value = net.json(&format!("{api}/sessionserver/session/minecraft/profile/{uuid}")).await.ok()?;
        let encoded = profile["properties"].as_array()?.iter().find(|p| p["name"] == "textures")?["value"].as_str()?.to_string();
        serde_json::from_slice::<Value>(&STANDARD.decode(encoded).ok()?).ok()
    };
    let Some(data) = read.await else { return (None, false, None) };
    let url = |kind: &str| data["textures"][kind]["url"].as_str().map(str::to_string);
    (url("SKIN"), data["textures"]["SKIN"]["metadata"]["model"] == "slim", url("CAPE"))
}

pub async fn service_login(net: &Net, api: &str, username: &str, password: &str) -> Result<Signed> {
    let client = new_id();
    let request = json!({
        "agent": { "name": "Minecraft", "version": 1 },
        "username": username, "password": password, "clientToken": client, "requestUser": false,
    });
    let (status, body) = net.post_json_status(&format!("{api}/authserver/authenticate"), &request).await?;
    if status != 200 {
        bail!("{}", service_error(&body));
    }
    let mut access = body["accessToken"].as_str().ok_or_else(|| anyhow!("Sunucu yanıtı bozuk"))?.to_string();

    // A login that owns several players picks none; the first one is chosen with a refresh.
    let mut profile = body["selectedProfile"].clone();
    if !profile.is_object() {
        profile = body["availableProfiles"][0].clone();
        if !profile.is_object() {
            bail!("Bu hesapta oyuncu yok");
        }
        let select = json!({ "accessToken": access, "clientToken": client, "selectedProfile": { "id": profile["id"], "name": profile["name"] } });
        let (status, body) = net.post_json_status(&format!("{api}/authserver/refresh"), &select).await?;
        if status != 200 {
            bail!("{}", service_error(&body));
        }
        access = body["accessToken"].as_str().ok_or_else(|| anyhow!("Sunucu yanıtı bozuk"))?.to_string();
    }
    let uuid = profile["id"].as_str().ok_or_else(|| anyhow!("Sunucu yanıtı bozuk"))?.to_string();
    let name = profile["name"].as_str().ok_or_else(|| anyhow!("Sunucu yanıtı bozuk"))?.to_string();
    let (skin_url, slim, cape_url) = service_textures(net, api, &uuid).await;
    Ok(Signed { tokens: Tokens { access, client, ..Default::default() }, uuid, name, skin_url, slim, cape_url })
}

async fn service_session(net: &Net, api: &str, mut tokens: Tokens) -> Result<Tokens> {
    let current = json!({ "accessToken": tokens.access, "clientToken": tokens.client });
    let (status, _) = net.post_json_status(&format!("{api}/authserver/validate"), &current).await?;
    if status == 204 {
        return Ok(tokens);
    }
    let (status, body) = net.post_json_status(&format!("{api}/authserver/refresh"), &current).await?;
    if status != 200 {
        bail!("Oturumun süresi doldu, hesabı yeniden ekle");
    }
    tokens.access = body["accessToken"].as_str().ok_or_else(|| anyhow!("Sunucu yanıtı bozuk"))?.to_string();
    Ok(tokens)
}

// ---- Starting the game --------------------------------------------------------

pub struct Session {
    pub auth: SessionAuth,
    pub agent_args: Vec<String>,
}

/// A fresh session for a signed-in account, renewing its token when needed.
pub async fn session(net: &Net, paths: &Paths, account: &Account, client: &str) -> Result<Session> {
    let saved = tokens(paths, &account.id).ok_or_else(|| anyhow!("Bu hesabın oturumu bu bilgisayarda yok, hesabı yeniden ekle"))?;
    match account.kind {
        AccountKind::Microsoft => {
            let current = if now_secs() + REFRESH_MARGIN_SECS < saved.expires_at {
                saved
            } else {
                let tokens = microsoft_refresh(net, &Endpoints::default(), client, &saved).await?.tokens;
                store_tokens(paths, &account.id, tokens.clone())?;
                tokens
            };
            Ok(Session { auth: SessionAuth { token: current.access, user_type: "msa", xuid: current.xuid }, agent_args: Vec::new() })
        }
        _ => {
            let renewed = service_session(net, &account.service, saved).await?;
            store_tokens(paths, &account.id, renewed.clone())?;
            let agent = skins::ensure_agent(net, paths).await?;
            let mut agent_args = vec![format!("-javaagent:{}={}", agent.to_string_lossy(), account.service)];
            // Saves the game a request at startup; without it the agent simply fetches this itself.
            if let Ok(meta) = net.bytes(&account.service).await {
                agent_args.push(format!("-Dauthlibinjector.yggdrasil.prefetched={}", STANDARD.encode(meta)));
            }
            Ok(Session { auth: SessionAuth { token: renewed.access, user_type: "mojang", xuid: String::new() }, agent_args })
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    pub(crate) type Route = (u16, Value);

    /// Answers each path from a script; a path listed twice answers in order.
    pub(crate) async fn fake_server(routes: Vec<(&'static str, Route)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let routes = std::sync::Arc::new(Mutex::new(routes));
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { return };
                let routes = routes.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut chunk = [0u8; 4096];
                    loop {
                        let n = socket.read(&mut chunk).await.unwrap_or(0);
                        request.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&request).into_owned();
                        let Some(end) = text.find("\r\n\r\n") else {
                            if n == 0 { return } else { continue }
                        };
                        let length = text[..end].lines()
                            .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        if request.len() >= end + 4 + length || n == 0 {
                            break;
                        }
                    }
                    let text = String::from_utf8_lossy(&request).into_owned();
                    let path = text.split_whitespace().nth(1).unwrap_or("").split('?').next().unwrap_or("").to_string();
                    let reply = {
                        let mut list = routes.lock().unwrap();
                        list.iter().position(|(p, _)| *p == path).map(|i| list.remove(i).1)
                    };
                    let (status, body) = reply.unwrap_or((500, json!({})));
                    let body = body.to_string();
                    let head = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(body.as_bytes()).await;
                });
            }
        });
        address
    }

    fn endpoints(base: &str) -> Endpoints {
        Endpoints { login: base.to_string(), xbox: format!("{base}/xbox"), xsts: format!("{base}/xsts"), minecraft: base.to_string() }
    }

    fn device() -> (Route, Route) {
        ((200, json!({ "user_code": "ABCD", "verification_uri": "https://microsoft.com/link", "device_code": "d", "expires_in": 60, "interval": 0 })),
         (200, json!({ "access_token": "ms", "refresh_token": "r2" })))
    }

    fn xbox() -> Route {
        (200, json!({ "Token": "xbl" }))
    }

    fn xsts() -> Route {
        (200, json!({ "Token": "xsts", "DisplayClaims": { "xui": [{ "uhs": "12345" }] } }))
    }

    #[tokio::test]
    async fn the_microsoft_chain_waits_for_the_player_and_returns_the_profile() {
        let (start, done) = device();
        let base = fake_server(vec![
            ("/devicecode", start),
            ("/token", (400, json!({ "error": "authorization_pending" }))),
            ("/token", done),
            ("/xbox", xbox()),
            ("/xsts", xsts()),
            ("/authentication/login_with_xbox", (200, json!({ "access_token": "mc", "expires_in": 3600 }))),
            ("/minecraft/profile", (200, json!({ "id": "abc", "name": "Keykus",
                "skins": [{ "state": "INACTIVE", "url": "x" }, { "state": "ACTIVE", "url": "skin", "variant": "SLIM" }], "capes": [] }))),
        ]).await;
        let (net, ep) = (Net::new().unwrap(), endpoints(&base));
        let code = device_start(&net, &ep, "client").await.unwrap();
        assert_eq!(code.user_code, "ABCD");
        let signed = device_wait(&net, &ep, "client", &code).await.unwrap();
        assert_eq!((signed.name.as_str(), signed.uuid.as_str(), signed.slim), ("Keykus", "abc", true));
        assert_eq!(signed.skin_url.as_deref(), Some("skin"));
        assert_eq!((signed.tokens.access.as_str(), signed.tokens.refresh.as_str(), signed.tokens.xuid.as_str()), ("mc", "r2", "12345"));
    }

    #[tokio::test]
    async fn common_microsoft_failures_are_explained() {
        let base = fake_server(vec![("/xbox", xbox()), ("/xsts", (401, json!({ "XErr": 2148916238u64 })))]).await;
        let e = minecraft_login(&Net::new().unwrap(), &endpoints(&base), "ms", String::new()).await.err().unwrap();
        assert!(e.to_string().contains("18 yaş"));

        let base = fake_server(vec![("/xbox", xbox()), ("/xsts", xsts()), ("/authentication/login_with_xbox", (403, json!({})))]).await;
        let e = minecraft_login(&Net::new().unwrap(), &endpoints(&base), "ms", String::new()).await.err().unwrap();
        assert!(e.to_string().contains("onaylanmamış"));

        let base = fake_server(vec![("/xbox", xbox()), ("/xsts", xsts()),
            ("/authentication/login_with_xbox", (200, json!({ "access_token": "mc" }))), ("/minecraft/profile", (404, json!({})))]).await;
        let e = minecraft_login(&Net::new().unwrap(), &endpoints(&base), "ms", String::new()).await.err().unwrap();
        assert!(e.to_string().contains("Minecraft yok"));
    }

    #[tokio::test]
    async fn a_service_login_with_several_players_picks_the_first() {
        let base = fake_server(vec![
            ("/authserver/authenticate", (200, json!({ "accessToken": "a1", "availableProfiles": [{ "id": "u1", "name": "Bir" }, { "id": "u2", "name": "Iki" }] }))),
            ("/authserver/refresh", (200, json!({ "accessToken": "a2" }))),
        ]).await;
        let signed = service_login(&Net::new().unwrap(), &base, "mail", "pw").await.unwrap();
        assert_eq!((signed.name.as_str(), signed.uuid.as_str(), signed.tokens.access.as_str()), ("Bir", "u1", "a2"));
    }

    #[tokio::test]
    async fn a_wrong_password_reads_as_one() {
        let base = fake_server(vec![("/authserver/authenticate", (403, json!({ "error": "ForbiddenOperationException", "errorMessage": "Invalid credentials. Invalid username or password." })))]).await;
        let e = service_login(&Net::new().unwrap(), &base, "mail", "pw").await.err().unwrap();
        assert_eq!(e.to_string(), "Kullanıcı adı ya da şifre yanlış");
    }

    #[tokio::test]
    async fn an_expired_service_session_is_renewed() {
        let base = fake_server(vec![("/authserver/validate", (403, json!({}))), ("/authserver/refresh", (200, json!({ "accessToken": "new" })))]).await;
        let old = Tokens { access: "old".into(), client: "c".into(), ..Default::default() };
        assert_eq!(service_session(&Net::new().unwrap(), &base, old).await.unwrap().access, "new");
    }

    #[test]
    fn passwords_only_go_to_secure_addresses() {
        assert!(usable_service("https://authserver.ely.by/api/authlib-injector"));
        assert!(usable_service("http://localhost:8080/api"));
        assert!(!usable_service("http://example.com/api"));
        assert!(!usable_service("ftp://example.com"));
        assert!(!usable_service("nonsense"));
    }

    #[test]
    fn the_vault_is_encrypted_and_round_trips() {
        let root = std::env::temp_dir().join(format!("keykus-vault-{}", new_id()));
        let paths = Paths { root: root.clone() };
        store_tokens(&paths, "a", Tokens { access: "gizli-anahtar".into(), ..Default::default() }).unwrap();
        let raw = std::fs::read(vault_file(&paths)).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("gizli-anahtar"));
        assert_eq!(tokens(&paths, "a").unwrap().access, "gizli-anahtar");
        forget(&paths, "a").unwrap();
        assert!(tokens(&paths, "a").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
