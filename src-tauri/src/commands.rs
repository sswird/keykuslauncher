//! Everything the page can ask the backend to do.

use crate::catalog::{self, Ctx};
use crate::crash::{self, Finding, Fix};
use crate::auth;
use crate::extras;
use crate::gameart;
use crate::hardware;
use crate::game::{self, LaunchExtras, QuickPlay};
use crate::importer::{self, Found};
use crate::modpack;
use crate::mods;
use crate::options;
use crate::net::{stage, Progress, Report};
use crate::precheck::{self, Issue};
use crate::servers;
use crate::skins::{self, LibraryItem, TextureKind};
use crate::store::{self, Account, AccountKind, Data, Kind, Loader, PackRef, Profile, Session, Settings, Source, WindowState};
use crate::worlds;
use crate::{err, App, R};
use anyhow::{anyhow, Context};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::oneshot;

fn text_err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn open_in_explorer(path: &Path) -> R<()> {
    std::fs::create_dir_all(path).map_err(text_err)?;
    std::process::Command::new("explorer").arg(path).spawn().map_err(text_err)?;
    Ok(())
}

// ---- State -----------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StateDto {
    data: Data,
    running: Vec<String>,
    total_memory_mb: u32,
    data_dir: String,
    curseforge_ready: bool,
    microsoft_ready: bool,
    image_search_ready: bool,
    pending_play: Option<String>,
    hosts: Vec<crate::hostcmd::HostStatus>,
}

#[tauri::command]
pub fn get_state(state: State<'_, App>) -> StateDto {
    StateDto {
        data: state.read(Clone::clone),
        running: state.running.lock().unwrap().keys().cloned().collect(),
        total_memory_mb: state.total_memory_mb,
        data_dir: state.paths.root.to_string_lossy().into_owned(),
        curseforge_ready: !state.cf_key().is_empty(),
        microsoft_ready: !state.ms_client().is_empty(),
        image_search_ready: !state.image_key().is_empty(),
        pending_play: state.pending_play.lock().unwrap().take(),
        hosts: state.hosts.statuses(),
    }
}

#[tauri::command]
pub async fn list_versions(state: State<'_, App>) -> R<Vec<game::ManifestEntry>> {
    game::manifest(&state.net, &state.paths).await.map_err(err)
}

#[tauri::command]
pub async fn loader_versions(state: State<'_, App>, loader: Loader, game: String) -> R<Vec<String>> {
    game::loader_versions(&state.net, loader, &game).await.map_err(err)
}

// ---- Profiles --------------------------------------------------------------

#[tauri::command]
pub async fn save_profile(state: State<'_, App>, mut profile: Profile) -> R<Profile> {
    profile.name = profile.name.trim().to_string();
    if profile.name.is_empty() {
        return Err("Profil adı boş olamaz".into());
    }
    let previous = state.read(|d| d.profiles.iter().find(|p| p.id == profile.id).cloned());

    profile.loader_version = if profile.loader == Loader::Vanilla {
        None
    } else if profile.loader_version.is_some() {
        profile.loader_version
    } else {
        Some(game::latest_loader(&state.net, profile.loader, &profile.version).await.map_err(err)?)
    };

    if profile.id.is_empty() {
        profile.id = store::new_id();
    }
    std::fs::create_dir_all(state.paths.instance(&profile.id)).map_err(text_err)?;

    let saved = profile.clone();
    let kept = previous.map(|p| (p.last_played, p.play_seconds, p.pack));
    state.write(|d| {
        match d.profiles.iter_mut().find(|p| p.id == saved.id) {
            Some(existing) => {
                *existing = saved.clone();
                if let Some((last_played, play_seconds, pack)) = kept {
                    existing.last_played = last_played;
                    existing.play_seconds = play_seconds;
                    existing.pack = pack;
                }
            }
            None => d.profiles.push(saved.clone()),
        }
        d.selected_profile = Some(saved.id.clone());
    })?;
    Ok(profile)
}

#[tauri::command]
pub fn delete_profile(state: State<'_, App>, id: String) -> R<()> {
    if state.running.lock().unwrap().contains_key(&id) {
        return Err("Çalışan profil silinemez".into());
    }
    state.profile(&id)?;
    let dir = state.paths.instance(&id);
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(text_err)?;
    }
    state.write(|d| {
        d.profiles.retain(|p| p.id != id);
        d.history.retain(|s| s.profile_id != id);
        if d.selected_profile.as_deref() == Some(id.as_str()) {
            d.selected_profile = d.profiles.first().map(|p| p.id.clone());
        }
    })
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

#[tauri::command]
pub async fn duplicate_profile(state: State<'_, App>, id: String) -> R<Profile> {
    if state.running.lock().unwrap().contains_key(&id) {
        return Err("Çalışan profil kopyalanamaz".into());
    }
    let mut copy = state.profile(&id)?;
    let (from, new_id) = (state.paths.instance(&id), store::new_id());
    let to = state.paths.instance(&new_id);
    copy.id = new_id;
    copy.name = format!("{} kopya", copy.name);
    copy.last_played = 0;
    copy.play_seconds = 0;

    tokio::task::spawn_blocking(move || copy_tree(&from, &to))
        .await
        .map_err(text_err)?
        .map_err(text_err)?;

    let saved = copy.clone();
    state.write(|d| {
        d.selected_profile = Some(saved.id.clone());
        d.profiles.push(saved);
    })?;
    Ok(copy)
}

#[tauri::command]
pub fn select_profile(state: State<'_, App>, id: String) -> R<()> {
    state.write(|d| d.selected_profile = Some(id))
}

#[tauri::command]
pub fn open_folder(state: State<'_, App>, profile_id: Option<String>) -> R<()> {
    let dir = match profile_id {
        Some(id) => state.paths.instance(&id),
        None => state.paths.root.clone(),
    };
    open_in_explorer(&dir)
}

fn folder_size(path: &Path) -> u64 {
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => folder_size(&e.path()),
            _ => e.metadata().map(|m| m.len()).unwrap_or(0),
        })
        .sum()
}

#[tauri::command]
pub async fn profile_stats(state: State<'_, App>, profile_id: String) -> R<u64> {
    let dir = state.paths.instance(&profile_id);
    tokio::task::spawn_blocking(move || folder_size(&dir)).await.map_err(text_err)
}

/// Copies keybinds, video settings and the server list from another profile.
#[tauri::command]
pub fn copy_game_options(state: State<'_, App>, from: String, to: String) -> R<u32> {
    state.profile(&from)?;
    state.profile(&to)?;
    let (source, target) = (state.paths.instance(&from), state.paths.instance(&to));
    let mut copied = 0;
    for file in ["options.txt", "optionsof.txt", "optionsshaders.txt", "servers.dat"] {
        if source.join(file).exists() {
            std::fs::copy(source.join(file), target.join(file)).map_err(text_err)?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn write_shortcut(exe: &Path, profile_id: &str, name: &str, dir: &Path) -> anyhow::Result<PathBuf> {
    let safe: String = name.chars().filter(|c| !"<>:\"/\\|?*".contains(*c)).collect();
    let file = dir.join(format!("{}.lnk", safe.trim()));
    let mut link = mslnk::ShellLink::new(exe).map_err(|e| anyhow!("{e}"))?;
    link.set_arguments(Some(format!("--play {profile_id}")));
    link.set_icon_location(Some(exe.to_string_lossy().into_owned()));
    link.set_working_dir(exe.parent().map(|p| p.to_string_lossy().into_owned()));
    link.create_lnk(&file).map_err(|e| anyhow!("{e}"))?;
    Ok(file)
}

#[tauri::command]
pub fn create_shortcut(state: State<'_, App>, profile_id: String) -> R<()> {
    let profile = state.profile(&profile_id)?;
    let exe = std::env::current_exe().map_err(text_err)?;
    let desktop = dirs::desktop_dir().ok_or("Masaüstü bulunamadı")?;
    write_shortcut(&exe, &profile.id, &profile.name, &desktop).map_err(err)?;
    Ok(())
}

// ---- Accounts and skins ----------------------------------------------------

#[tauri::command]
pub fn add_account(state: State<'_, App>, name: String) -> R<()> {
    let name = name.trim().to_string();
    if !store::valid_username(&name) {
        return Err("Kullanıcı adı 3-16 karakter olmalı: harf, rakam, alt çizgi".into());
    }
    state.write(|d| {
        if let Some(existing) = d.accounts.iter().find(|a| a.kind == AccountKind::Offline && a.name.eq_ignore_ascii_case(&name)) {
            d.selected_account = Some(existing.id.clone());
            return;
        }
        let account = Account { id: store::new_id(), uuid: store::offline_uuid(&name), name, ..Default::default() };
        d.selected_account = Some(account.id.clone());
        d.accounts.push(account);
    })
}

/// Saves a finished sign-in; signing in to the same account again just renews it.
async fn remember_login(state: &App, kind: AccountKind, service: String, service_name: String, signed: auth::Signed) -> R<String> {
    let (skin, cape) = auth::fetch_textures(&state.net, &state.paths, &signed).await;
    let existing = state.read(|d| d.accounts.iter().find(|a| a.kind == kind && a.service == service && a.uuid == signed.uuid).map(|a| a.id.clone()));
    let id = existing.unwrap_or_else(store::new_id);
    auth::store_tokens(&state.paths, &id, signed.tokens).map_err(err)?;
    let account = Account {
        id: id.clone(),
        name: signed.name.clone(),
        uuid: signed.uuid,
        skin: skin.map(|s| s.hash),
        slim: signed.slim,
        cape: cape.map(|c| c.hash),
        kind,
        service,
        service_name,
    };
    state.write(|d| {
        match d.accounts.iter_mut().find(|a| a.id == id) {
            Some(slot) => *slot = account,
            None => d.accounts.push(account),
        }
        d.selected_account = Some(id);
    })?;
    Ok(signed.name)
}

/// Shows the player a code to enter at Microsoft's site; the outcome arrives as an event.
#[tauri::command]
pub async fn ms_login_start(app: AppHandle, state: State<'_, App>) -> R<auth::DeviceCode> {
    let client = state.ms_client();
    if client.is_empty() {
        return Err("Önce Microsoft uygulama kimliğini gir".into());
    }
    let endpoints = auth::Endpoints::default();
    let code = auth::device_start(&state.net, &endpoints, &client).await.map_err(err)?;
    let shown = code.clone();
    let handle = app.clone();
    let task = tauri::async_runtime::spawn(async move {
        let state = handle.state::<App>();
        let outcome = match auth::device_wait(&state.net, &endpoints, &client, &code).await {
            Ok(signed) => remember_login(&state, AccountKind::Microsoft, String::new(), String::new(), signed).await,
            Err(e) => Err(err(e)),
        };
        let _ = handle.emit("ms-login", match outcome {
            Ok(name) => serde_json::json!({ "name": name }),
            Err(error) => serde_json::json!({ "error": error }),
        });
    });
    if let Some(previous) = state.ms_login.lock().unwrap().replace(task) {
        previous.abort();
    }
    Ok(shown)
}

#[tauri::command]
pub fn ms_login_cancel(state: State<'_, App>) {
    if let Some(task) = state.ms_login.lock().unwrap().take() {
        task.abort();
    }
}

/// Signs in to Ely.by, LittleSkin or any authlib-injector server; the password goes no further.
#[tauri::command]
pub async fn service_add(state: State<'_, App>, api: String, username: String, password: String) -> R<String> {
    let api = api.trim().trim_end_matches('/').to_string();
    let service_name = auth::check_service(&state.net, &api).await.map_err(err)?;
    let signed = auth::service_login(&state.net, &api, username.trim(), &password).await.map_err(err)?;
    remember_login(&state, AccountKind::Yggdrasil, api, service_name, signed).await
}

#[tauri::command]
pub fn select_account(state: State<'_, App>, id: String) -> R<()> {
    state.write(|d| d.selected_account = Some(id))
}

#[tauri::command]
pub fn remove_account(state: State<'_, App>, id: String) -> R<()> {
    auth::forget(&state.paths, &id).map_err(err)?;
    state.write(|d| {
        d.accounts.retain(|a| a.id != id);
        if d.selected_account.as_deref() == Some(id.as_str()) {
            d.selected_account = d.accounts.first().map(|a| a.id.clone());
        }
    })
}

#[tauri::command]
pub fn skin_library(state: State<'_, App>) -> Vec<LibraryItem> {
    skins::library(&state.paths)
}

fn apply_to_account(state: &App, account_id: &str, item: &LibraryItem) -> R<()> {
    state.write(|d| {
        if let Some(a) = d.accounts.iter_mut().find(|a| a.id == account_id) {
            match item.kind {
                TextureKind::Skin => {
                    a.skin = Some(item.hash.clone());
                    a.slim = item.slim;
                }
                TextureKind::Cape => a.cape = Some(item.hash.clone()),
            }
        }
    })
}

fn add_skin_file(state: &App, account_id: &str, path: &Path, kind: TextureKind) -> R<LibraryItem> {
    let bytes = std::fs::read(path).map_err(text_err)?;
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let item = match kind {
        TextureKind::Skin => skins::add_skin_bytes(&state.paths, &bytes, &name),
        TextureKind::Cape => skins::add_texture(&state.paths, &bytes, kind, &name, false),
    }
    .map_err(err)?;
    apply_to_account(state, account_id, &item)?;
    Ok(item)
}

#[tauri::command]
pub async fn skin_pick(state: State<'_, App>, account_id: String, kind: TextureKind) -> R<Option<LibraryItem>> {
    let Some(file) = rfd::AsyncFileDialog::new().set_title("PNG seç").add_filter("PNG", &["png"]).pick_file().await else {
        return Ok(None);
    };
    add_skin_file(&state, &account_id, file.path(), kind).map(Some)
}

#[tauri::command]
pub fn skin_add_file(state: State<'_, App>, account_id: String, path: PathBuf, kind: TextureKind) -> R<LibraryItem> {
    add_skin_file(&state, &account_id, &path, kind)
}

async fn apply_skin_input(state: &App, account_id: &str, input: &str) -> R<()> {
    let fetched = skins::fetch_from_input(&state.net, &state.paths, input).await.map_err(err)?;
    if let Some(skin) = &fetched.skin {
        apply_to_account(state, account_id, skin)?;
    }
    if let Some(cape) = &fetched.cape {
        apply_to_account(state, account_id, cape)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn skin_from_input(state: State<'_, App>, account_id: String, input: String) -> R<()> {
    apply_skin_input(&state, &account_id, &input).await
}

// ---- Browsing skin sites ---------------------------------------------------

const SKIN_WINDOW: &str = "skins";
/// A made-up host: the page's button navigates here and the launcher cancels and acts on it.
const APPLY_HOST: &str = "keykus.invalid";

fn skin_site(id: &str) -> Option<&'static str> {
    match id {
        "namemc" => Some("https://namemc.com/minecraft-skins"),
        "skindex" => Some("https://www.minecraftskins.com/"),
        "planet" => Some("https://www.planetminecraft.com/skins/"),
        "ely" => Some("https://ely.by/skins"),
        _ => None,
    }
}

/// Adds a floating button on NameMC skin and profile pages, plus the little notice the
/// launcher uses to confirm a skin arrived. Plain DOM; these pages have no launcher access.
const SKIN_PAGE_SCRIPT: &str = r#"
(() => {
  if (window.top !== window) return;
  const pill = 'position:fixed;z-index:2147483647;right:22px;bottom:22px;padding:13px 20px;border:0;border-radius:12px;font:600 15px system-ui,sans-serif;background:#ededf0;color:#0e0e10;box-shadow:0 10px 30px rgba(0,0,0,.4);';
  window.__keykusNotice = (text) => {
    const n = document.createElement('div');
    n.textContent = text;
    n.style.cssText = pill + 'bottom:80px;background:#17171a;color:#ededf0;';
    document.documentElement.append(n);
    setTimeout(() => n.remove(), 3500);
  };
  const add = () => {
    if (!/(^|\.)namemc\.com$/.test(location.hostname)) return;
    const skin = location.pathname.match(/\/skin\/([0-9a-fA-F]+)/);
    const profile = location.pathname.match(/\/profile\/([\w]{1,16})/);
    if (!skin && !profile) return;
    const b = document.createElement('button');
    b.textContent = "Keykus Launcher'a al";
    b.style.cssText = pill + 'cursor:pointer;';
    b.onclick = () => {
      location.href = 'https://keykus.invalid/apply?' + (skin ? 'skin=' + skin[1] : 'player=' + profile[1]);
    };
    document.documentElement.append(b);
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', add);
  else add();
})();
"#;

fn notify_skin_window(app: &AppHandle, text: &'static str) {
    if let Some(window) = app.get_webview_window(SKIN_WINDOW) {
        let _ = window.eval(format!("window.__keykusNotice && window.__keykusNotice('{text}')"));
    }
}

fn report_skin_result(app: &AppHandle, result: R<()>) {
    match result {
        Ok(()) => {
            notify_skin_window(app, "Skin uygulandı");
            let _ = app.emit("skin-added", ());
        }
        Err(e) => {
            notify_skin_window(app, "Bu skin alınamadı");
            let _ = app.emit("skin-failed", e);
        }
    }
}

fn apply_from_skin_window(app: AppHandle, input: String) {
    tauri::async_runtime::spawn(async move {
        let state = app.state::<App>();
        let result = match state.read(|d| d.selected_account.clone()) {
            Some(account) => apply_skin_input(&state, &account, &input).await,
            None => Err("Önce bir hesap ekle".to_string()),
        };
        report_skin_result(&app, result);
    });
}

fn handle_skin_navigation(app: &AppHandle, url: &tauri::Url) -> bool {
    let host = url.host_str().unwrap_or("");
    if host == APPLY_HOST {
        let input = url.query_pairs().find_map(|(key, value)| match key.as_ref() {
            "skin" => Some(format!("https://namemc.com/skin/{value}")),
            "player" => Some(value.into_owned()),
            _ => None,
        });
        if let Some(input) = input {
            apply_from_skin_window(app.clone(), input);
        }
        return false;
    }
    // NameMC's download link is a plain link to the image, which would just display it.
    if host == "s.namemc.com" && url.path().to_ascii_lowercase().ends_with(".png") {
        apply_from_skin_window(app.clone(), url.to_string());
        return false;
    }
    true
}

fn handle_skin_download(app: &AppHandle, event: DownloadEvent<'_>) -> bool {
    match event {
        DownloadEvent::Requested { destination, .. } => {
            let state = app.state::<App>();
            let dir = state.paths.skins().join(".incoming");
            let _ = std::fs::create_dir_all(&dir);
            *destination = dir.join(format!("{}.png", store::new_id()));
        }
        DownloadEvent::Finished { path, success, .. } => {
            let Some(path) = path else { return true };
            let state = app.state::<App>();
            let account = state.read(|d| d.selected_account.clone());
            let result = match (success, account) {
                (false, _) => Err("İndirme tamamlanamadı".to_string()),
                (true, None) => Err("Önce bir hesap ekle".to_string()),
                (true, Some(account)) => add_skin_file(&state, &account, &path, TextureKind::Skin).map(|_| ()),
            };
            let _ = std::fs::remove_file(path);
            report_skin_result(app, result);
        }
        _ => {}
    }
    true
}

#[tauri::command]
pub async fn skin_browse(app: AppHandle, state: State<'_, App>, site: String) -> R<()> {
    let address = skin_site(&site).ok_or("Bilinmeyen site")?;
    let url: tauri::Url = address.parse().map_err(text_err)?;
    if let Some(window) = app.get_webview_window(SKIN_WINDOW) {
        window.navigate(url).map_err(text_err)?;
        let _ = window.unminimize();
        return window.set_focus().map_err(text_err);
    }

    let (nav_app, popup_app, download_app) = (app.clone(), app.clone(), app.clone());
    WebviewWindowBuilder::new(&app, SKIN_WINDOW, WebviewUrl::External(url))
        .title("Skin seç")
        .inner_size(1120.0, 780.0)
        .center()
        .data_directory(state.paths.webview())
        .initialization_script(SKIN_PAGE_SCRIPT)
        .on_navigation(move |url| handle_skin_navigation(&nav_app, url))
        // Links opening a new tab stay in this window, where downloads are watched.
        .on_new_window(move |url, _| {
            if let Some(window) = popup_app.get_webview_window(SKIN_WINDOW) {
                let _ = window.navigate(url);
            }
            NewWindowResponse::Deny
        })
        .on_download(move |_, event| handle_skin_download(&download_app, event))
        .build()
        .map_err(text_err)?;
    Ok(())
}

#[tauri::command]
pub fn skin_apply(state: State<'_, App>, account_id: String, hash: String, slim: Option<bool>) -> R<()> {
    let mut item = skins::library(&state.paths)
        .into_iter()
        .find(|i| i.hash == hash)
        .ok_or("Doku bulunamadı")?;
    if let Some(slim) = slim {
        item.slim = slim;
    }
    apply_to_account(&state, &account_id, &item)
}

#[tauri::command]
pub fn skin_clear(state: State<'_, App>, account_id: String, kind: TextureKind) -> R<()> {
    state.write(|d| {
        if let Some(a) = d.accounts.iter_mut().find(|a| a.id == account_id) {
            match kind {
                TextureKind::Skin => a.skin = None,
                TextureKind::Cape => a.cape = None,
            }
        }
    })
}

#[tauri::command]
pub fn skin_remove(state: State<'_, App>, hash: String) -> R<()> {
    skins::remove_texture(&state.paths, &hash).map_err(err)?;
    state.write(|d| {
        for a in &mut d.accounts {
            if a.skin.as_deref() == Some(hash.as_str()) {
                a.skin = None;
            }
            if a.cape.as_deref() == Some(hash.as_str()) {
                a.cape = None;
            }
        }
    })
}

// ---- Settings --------------------------------------------------------------

#[tauri::command]
pub fn save_settings(state: State<'_, App>, settings: Settings) -> R<()> {
    state.write(|d| d.settings = settings)
}

#[tauri::command]
pub async fn pick_java() -> Option<String> {
    rfd::AsyncFileDialog::new()
        .set_title("Java seç")
        .add_filter("Java", &["exe"])
        .pick_file()
        .await
        .map(|f| f.path().to_string_lossy().into_owned())
}

// ---- Installed content -----------------------------------------------------

#[tauri::command]
pub async fn mods_list(state: State<'_, App>, profile_id: String, kind: Kind) -> R<Vec<mods::LocalMod>> {
    let dir = state.paths.content(&profile_id, kind);
    tokio::task::spawn_blocking(move || mods::list(&dir, kind)).await.map_err(text_err)
}

#[tauri::command]
pub fn mods_count(state: State<'_, App>, profile_id: String) -> usize {
    mods::count_enabled(&state.paths.mods(&profile_id))
}

#[tauri::command]
pub fn mods_toggle(state: State<'_, App>, profile_id: String, kind: Kind, file: String) -> R<()> {
    mods::toggle(&state.paths.content(&profile_id, kind), &file).map_err(err)
}

#[tauri::command]
pub fn mods_remove(state: State<'_, App>, profile_id: String, kind: Kind, file: String) -> R<()> {
    mods::remove(&state.paths.content(&profile_id, kind), &file).map_err(err)
}

#[tauri::command]
pub fn mods_add(state: State<'_, App>, profile_id: String, kind: Kind, files: Vec<PathBuf>) -> R<usize> {
    mods::add_files(&state.paths.content(&profile_id, kind), kind, &files).map_err(err)
}

#[tauri::command]
pub async fn mods_pick(state: State<'_, App>, profile_id: String, kind: Kind) -> R<usize> {
    let ext = if kind == Kind::Mod { "jar" } else { "zip" };
    let Some(files) = rfd::AsyncFileDialog::new()
        .set_title("Dosya ekle")
        .add_filter("Dosya", &[ext])
        .pick_files()
        .await
    else {
        return Ok(0);
    };
    let files: Vec<PathBuf> = files.iter().map(|f| f.path().to_path_buf()).collect();
    mods::add_files(&state.paths.content(&profile_id, kind), kind, &files).map_err(err)
}

#[tauri::command]
pub fn mods_can_undo(state: State<'_, App>, profile_id: String, kind: Kind) -> bool {
    mods::can_undo(&state.paths.content(&profile_id, kind))
}

#[tauri::command]
pub fn mods_undo(state: State<'_, App>, profile_id: String, kind: Kind) -> R<usize> {
    mods::undo_last_update(&state.paths.content(&profile_id, kind)).map_err(err)
}

/// Builds a catalog context from `CtxParts` without repeating the field list everywhere.
macro_rules! ctx {
    ($state:expr, $parts:expr, $kind:expr) => {
        Ctx {
            net: &$state.net,
            cf_key: &$parts.key,
            dir: &$parts.dir,
            game: &$parts.game,
            loader: $parts.loader,
            kind: $kind,
            host: None,
        }
    };
}

#[tauri::command]
pub async fn mods_boost(state: State<'_, App>, profile_id: String) -> R<catalog::InstallResult> {
    let parts = state.ctx_parts(&profile_id, Kind::Mod)?;
    let ctx = ctx!(state, parts, Kind::Mod);
    catalog::boost(&ctx).await.map_err(err)
}

#[tauri::command]
pub async fn mods_identify(state: State<'_, App>, profile_id: String, kind: Kind) -> R<usize> {
    let parts = state.ctx_parts(&profile_id, kind)?;
    let ctx = ctx!(state, parts, kind);
    catalog::identify(&ctx).await.map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallableDep {
    dep: String,
    title: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrecheckResult {
    issues: Vec<Issue>,
    installable: Vec<InstallableDep>,
}

#[tauri::command]
pub async fn precheck(state: State<'_, App>, profile_id: String) -> R<PrecheckResult> {
    let parts = state.ctx_parts(&profile_id, Kind::Mod)?;
    let (dir, loader, game) = (parts.dir.clone(), parts.loader, parts.game.clone());
    let mut issues = tokio::task::spawn_blocking(move || precheck::check(&mods::enabled_jars(&dir), loader, &game))
        .await
        .map_err(text_err)?;
    // A jar for another loader is simply ignored; in a modpack that was the author's choice.
    if state.profile(&profile_id)?.pack.is_some() {
        issues.retain(|i| !matches!(i, Issue::WrongLoader { .. }));
    }

    let mut wanted: Vec<String> = issues
        .iter()
        .filter_map(|i| match i {
            Issue::MissingDep { dep, .. } => Some(dep.clone()),
            _ => None,
        })
        .collect();
    wanted.sort();
    wanted.dedup();

    let ctx = ctx!(state, parts, Kind::Mod);
    let mut installable = Vec::new();
    for dep in wanted {
        if let Some(meta) = catalog::resolve_dependency(&ctx, &dep).await {
            installable.push(InstallableDep { dep, title: meta.title });
        }
    }
    Ok(PrecheckResult { issues, installable })
}

#[tauri::command]
pub async fn apply_fix(state: State<'_, App>, profile_id: String, fix: Fix) -> R<()> {
    let edit = |f: &dyn Fn(&mut Profile, &mut Settings)| {
        state.write(|d| {
            let settings = &mut d.settings;
            if let Some(p) = d.profiles.iter_mut().find(|p| p.id == profile_id) {
                f(p, settings);
            }
        })
    };
    match fix {
        Fix::SetMemory { mb } => edit(&|p, _| p.memory_mb = mb),
        Fix::AutoJava => edit(&|p, s| {
            p.java_path.clear();
            s.java_path.clear();
        }),
        Fix::ClearJvmArgs => edit(&|p, s| {
            p.jvm_args.clear();
            s.jvm_args.clear();
        }),
        Fix::DisableMod { file, .. } => mods::toggle(&state.paths.mods(&profile_id), &file).map_err(err),
        Fix::InstallMod { dep } => {
            let parts = state.ctx_parts(&profile_id, Kind::Mod)?;
            let ctx = ctx!(state, parts, Kind::Mod);
            let meta = catalog::resolve_dependency(&ctx, &dep)
                .await
                .ok_or_else(|| format!("{dep} bu profil için bulunamadı"))?;
            // Often the mod is right there, just switched off.
            let known = mods::read_index(&parts.dir).remove(&mods::index_key(Source::Modrinth, &meta.id));
            if let Some(entry) = known {
                let disabled = format!("{}{}", entry.file, mods::DISABLED);
                if parts.dir.join(&disabled).exists() {
                    return mods::toggle(&parts.dir, &disabled).map_err(err);
                }
            }
            catalog::install(&ctx, Source::Modrinth, &meta.id, None, None).await.map_err(err)?;
            Ok(())
        }
        // The page starts a launch with `repair` set; there is nothing to change here.
        Fix::Repair => Ok(()),
    }
}

// ---- Catalog ---------------------------------------------------------------

/// Modpacks aren't tied to a profile; everything else is.
fn parts_for(state: &App, profile_id: Option<&str>, kind: Kind) -> R<crate::CtxParts> {
    match profile_id {
        Some(id) if kind != Kind::Modpack => state.ctx_parts(id, kind),
        _ => Ok(crate::CtxParts {
            game: String::new(),
            loader: Loader::Vanilla,
            dir: state.paths.meta().join("no-profile"),
            key: state.cf_key(),
        }),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchArgs {
    profile_id: Option<String>,
    kind: Kind,
    source: String,
    query: String,
    sort: String,
    category: String,
    offset: u32,
    game: Option<String>,
    loader: Option<Loader>,
}

#[tauri::command]
pub async fn catalog_search(state: State<'_, App>, args: SearchArgs) -> R<catalog::SearchResult> {
    let mut parts = parts_for(&state, args.profile_id.as_deref(), args.kind)?;
    if args.kind == Kind::Modpack {
        parts.game = args.game.unwrap_or_default();
        parts.loader = args.loader.unwrap_or_default();
    }
    let ctx = ctx!(state, parts, args.kind);
    let mut result = catalog::search(&ctx, &args.source, &args.query, &args.sort, &args.category, args.offset)
        .await
        .map_err(err)?;

    if args.kind == Kind::Modpack {
        let packs: Vec<(Option<Source>, String)> = state.read(|d| {
            d.profiles.iter().filter_map(|p| p.pack.as_ref().map(|r| (r.source, r.project.clone()))).collect()
        });
        for hit in &mut result.hits {
            hit.installed = packs.iter().any(|(s, id)| *s == Some(hit.source) && *id == hit.id);
        }
    }
    Ok(result)
}

#[tauri::command]
pub async fn catalog_detail(state: State<'_, App>, profile_id: Option<String>, kind: Kind, source: Source, id: String) -> R<catalog::Detail> {
    let parts = parts_for(&state, profile_id.as_deref(), kind)?;
    let ctx = ctx!(state, parts, kind);
    catalog::detail(&ctx, source, &id).await.map_err(err)
}

#[tauri::command]
pub async fn catalog_versions(state: State<'_, App>, profile_id: Option<String>, kind: Kind, source: Source, id: String) -> R<Vec<catalog::FileVersion>> {
    let parts = parts_for(&state, profile_id.as_deref(), kind)?;
    let ctx = ctx!(state, parts, kind);
    catalog::versions(&ctx, source, &id).await.map_err(err)
}

#[tauri::command]
pub async fn catalog_check(state: State<'_, App>, profile_id: String, kind: Kind, source: Source, id: String, slug: String, title: String) -> R<Option<mods::Duplicate>> {
    let parts = state.ctx_parts(&profile_id, kind)?;
    let ctx = ctx!(state, parts, kind);
    Ok(catalog::check_duplicate(&ctx, source, &id, &slug, &title).await)
}

#[tauri::command]
pub async fn catalog_install(
    state: State<'_, App>,
    profile_id: String,
    kind: Kind,
    source: Source,
    id: String,
    version: Option<String>,
    replace: Option<String>,
) -> R<catalog::InstallResult> {
    let parts = state.ctx_parts(&profile_id, kind)?;
    let ctx = ctx!(state, parts, kind);
    catalog::install(&ctx, source, &id, version.as_deref(), replace.as_deref()).await.map_err(err)
}

#[tauri::command]
pub async fn catalog_updates(state: State<'_, App>, profile_id: String, kind: Kind) -> R<Vec<catalog::Update>> {
    let parts = state.ctx_parts(&profile_id, kind)?;
    let ctx = ctx!(state, parts, kind);
    Ok(catalog::updates(&ctx).await)
}

#[tauri::command]
pub fn open_url(url: String) -> R<()> {
    let parsed = reqwest::Url::parse(&url).map_err(text_err)?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Bu bağlantı açılamaz".into());
    }
    std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", parsed.as_str()])
        .spawn()
        .map_err(text_err)?;
    Ok(())
}

// ---- Long-running work on a profile ----------------------------------------

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct GameState {
    profile_id: String,
    state: &'static str,
    message: Option<String>,
    findings: Vec<Finding>,
    report: Option<String>,
}

fn emit_state(app: &AppHandle, profile_id: &str, state: &'static str, message: Option<String>) {
    let _ = app.emit("game-state", GameState {
        profile_id: profile_id.to_string(),
        state,
        message,
        findings: Vec::new(),
        report: None,
    });
}

fn progress_reporter(app: &AppHandle, profile_id: &str) -> Report {
    let (app, id) = (app.clone(), profile_id.to_string());
    Arc::new(move |p: Progress| {
        let _ = app.emit("progress", (id.clone(), p));
    })
}

fn claim(state: &App, profile_id: &str) -> R<oneshot::Receiver<()>> {
    let (tx, rx) = oneshot::channel();
    let mut running = state.running.lock().unwrap();
    if running.contains_key(profile_id) {
        return Err("Bu profil şu an meşgul".into());
    }
    running.insert(profile_id.to_string(), tx);
    Ok(rx)
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct SetupDone {
    profile_id: String,
    name: String,
    blocked: Vec<modpack::Blocked>,
    warnings: Vec<String>,
}

/// Runs cancellable profile setup (modpack install, import) and reports how it went.
fn spawn_setup<F>(app: AppHandle, profile_id: String, cancel: oneshot::Receiver<()>, remove_on_failure: bool, work: F)
where
    F: Future<Output = anyhow::Result<SetupDone>> + Send + 'static,
{
    emit_state(&app, &profile_id, "preparing", None);
    tauri::async_runtime::spawn(async move {
        let result = tokio::select! {
            r = work => Some(r),
            _ = cancel => None,
        };
        let handle = app.state::<App>();
        handle.running.lock().unwrap().remove(&profile_id);

        let failed = !matches!(result, Some(Ok(_)));
        if failed && remove_on_failure {
            let _ = std::fs::remove_dir_all(handle.paths.instance(&profile_id));
            let _ = handle.write(|d| {
                d.profiles.retain(|p| p.id != profile_id);
                if d.selected_profile.as_deref() == Some(profile_id.as_str()) {
                    d.selected_profile = d.profiles.first().map(|p| p.id.clone());
                }
            });
        }
        match result {
            Some(Ok(done)) => {
                emit_state(&app, &profile_id, "stopped", None);
                let _ = app.emit("setup-done", done);
            }
            Some(Err(e)) => emit_state(&app, &profile_id, "failed", Some(err(e))),
            None => emit_state(&app, &profile_id, "stopped", None),
        }
    });
}

// ---- Modpacks --------------------------------------------------------------

enum PackOrigin {
    Remote { source: Source, project: String, version: Option<String> },
    Local(PathBuf),
}

async fn fetch_pack(app: &AppHandle, origin: &PackOrigin, report: &Report) -> anyhow::Result<(PathBuf, Option<PackRef>, bool)> {
    let state = app.state::<App>();
    match origin {
        PackOrigin::Local(path) => Ok((path.clone(), None, false)),
        PackOrigin::Remote { source, project, version } => {
            stage(report, "Modpack indiriliyor");
            let key = state.cf_key();
            let dir = state.paths.meta().join("packs");
            let ctx = Ctx { net: &state.net, cf_key: &key, dir: &dir, game: "", loader: Loader::Vanilla, kind: Kind::Modpack, host: None };
            let meta = catalog::project_meta(&ctx, *source, project).await?;
            let files = catalog::versions(&ctx, *source, &meta.id).await?;
            let chosen = match version {
                Some(v) => files.iter().find(|f| f.id == *v),
                None => catalog::pick_best(&files),
            }
            .ok_or_else(|| anyhow!("Modpack dosyası bulunamadı"))?;
            let url = chosen.url.clone().ok_or_else(|| anyhow!("Yazar bu modpack'in launcher'dan indirilmesine izin vermiyor"))?;
            if !catalog::allowed_download(*source, &url) {
                anyhow::bail!("Güvenilmeyen indirme adresi: {url}");
            }

            tokio::fs::create_dir_all(&dir).await?;
            let archive = dir.join(format!("{}-{}", store::new_id(), mods::safe_name(&chosen.filename)));
            state.net.fetch(&crate::net::Download { url, path: archive.clone(), sha1: chosen.sha1.clone(), size: None }).await?;
            let reference = PackRef {
                source: Some(*source),
                project: meta.id.clone(),
                version: chosen.id.clone(),
                version_name: chosen.name.clone(),
                name: meta.title.clone(),
                icon: meta.icon.clone(),
            };
            Ok((archive, Some(reference), true))
        }
    }
}

async fn run_pack(app: AppHandle, profile_id: String, origin: PackOrigin) -> anyhow::Result<SetupDone> {
    let report = progress_reporter(&app, &profile_id);
    let state = app.state::<App>();
    let (archive, reference, temporary) = fetch_pack(&app, &origin, &report).await?;

    let instance = state.paths.instance(&profile_id);
    if modpack::is_backup(&archive) {
        let (a, i, r) = (archive.clone(), instance.clone(), report.clone());
        let restored = tokio::task::spawn_blocking(move || modpack::restore_backup(&a, &i, &r)).await?;
        if temporary {
            let _ = tokio::fs::remove_file(&archive).await;
        }
        let restored = restored?;
        let icon = match restored.icon {
            Some((ext, bytes)) => extras::save_profile_icon(&state.paths, &ext, &bytes).unwrap_or_default(),
            None => String::new(),
        };
        let b = restored.profile;
        let name = b.name.clone();
        state.write(|d| {
            if let Some(p) = d.profiles.iter_mut().find(|p| p.id == profile_id) {
                p.name = if b.name.trim().is_empty() { "Yedek".to_string() } else { b.name.clone() };
                p.version = b.version;
                p.loader = b.loader;
                p.loader_version = b.loader_version;
                p.memory_mb = b.memory_mb;
                p.icon = if !icon.is_empty() { icon } else if b.icon.is_empty() { "box".to_string() } else { b.icon };
                p.jvm_args = b.jvm_args;
                p.width = b.width;
                p.height = b.height;
                p.fullscreen = b.fullscreen;
                p.group = b.group;
                p.notes = b.notes;
                p.join_server = b.join_server;
                p.pack = b.pack;
                p.play_seconds = b.play_seconds;
            }
        })
        .map_err(|e| anyhow!(e))?;
        return Ok(SetupDone { profile_id, name, blocked: Vec::new(), warnings: Vec::new() });
    }
    let key = state.cf_key();
    let result = modpack::install(&state.net, &key, &archive, &instance, &report).await;
    if temporary {
        let _ = tokio::fs::remove_file(&archive).await;
    }
    let installed = result?;

    state.write(|d| {
        if let Some(p) = d.profiles.iter_mut().find(|p| p.id == profile_id) {
            p.version = installed.game.clone();
            p.loader = installed.loader;
            p.loader_version = installed.loader_version.clone();
            if p.name.is_empty() {
                p.name = installed.name.clone();
            }
            if let Some(r) = reference.clone() {
                p.pack = Some(r);
            } else if p.pack.is_none() {
                p.pack = Some(PackRef {
                    source: None,
                    version_name: installed.version_name.clone(),
                    name: installed.name.clone(),
                    ..Default::default()
                });
            }
        }
    })
    .map_err(|e| anyhow!(e))?;

    // Links the pack's mods to their pages. Purely cosmetic if it fails.
    stage(&report, "Modlar tanınıyor");
    for kind in [Kind::Mod, Kind::ResourcePack, Kind::Shader] {
        let dir = state.paths.content(&profile_id, kind);
        let ctx = Ctx { net: &state.net, cf_key: &key, dir: &dir, game: &installed.game, loader: installed.loader, kind, host: None };
        let _ = catalog::identify(&ctx).await;
    }

    Ok(SetupDone { profile_id, name: installed.name, blocked: installed.blocked, warnings: installed.warnings })
}

fn start_pack(app: AppHandle, state: &App, origin: PackOrigin, update: Option<String>, title: Option<String>) -> R<String> {
    let (profile_id, is_new) = match update {
        Some(id) => {
            state.profile(&id)?;
            (id, false)
        }
        None => {
            let id = store::new_id();
            let profile = Profile {
                id: id.clone(),
                name: title.unwrap_or_default(),
                icon: "package-open".to_string(),
                ..Default::default()
            };
            state.write(|d| {
                d.selected_profile = Some(id.clone());
                d.profiles.push(profile);
            })?;
            (id, true)
        }
    };
    let cancel = claim(state, &profile_id)?;
    let work = run_pack(app.clone(), profile_id.clone(), origin);
    spawn_setup(app, profile_id.clone(), cancel, is_new, work);
    Ok(profile_id)
}

#[tauri::command]
pub fn pack_install(
    app: AppHandle,
    state: State<'_, App>,
    source: Source,
    id: String,
    version: Option<String>,
    update_profile: Option<String>,
    title: Option<String>,
) -> R<String> {
    start_pack(app.clone(), &state, PackOrigin::Remote { source, project: id, version }, update_profile, title)
}

#[tauri::command]
pub fn pack_import(app: AppHandle, state: State<'_, App>, path: PathBuf) -> R<String> {
    // No title: the name written inside the pack is better than its file name.
    start_pack(app.clone(), &state, PackOrigin::Local(path), None, None)
}

#[tauri::command]
pub async fn pack_pick(app: AppHandle, state: State<'_, App>) -> R<Option<String>> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Modpack ya da yedek seç")
        .add_filter("Modpack ya da yedek", &["mrpack", "zip"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    start_pack(app.clone(), &state, PackOrigin::Local(file.path().to_path_buf()), None, None).map(Some)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    path: String,
    linked: usize,
    bundled: usize,
}

/// The profile's own picture, for a backup: (extension, bytes).
fn icon_bytes(paths: &crate::paths::Paths, icon: &str) -> Option<(String, Vec<u8>)> {
    let name = icon.strip_prefix("img:")?;
    let bytes = std::fs::read(paths.meta().join("icons").join(name)).ok()?;
    let ext = name.rsplit('.').next()?.to_string();
    Some((ext, bytes))
}

/// `format` is "mrpack" (default), "curseforge" or "backup". `path` skips the save dialog; the page never passes it, tests do.
#[tauri::command]
pub async fn pack_export(
    state: State<'_, App>,
    profile_id: String,
    format: Option<String>,
    worlds: Option<bool>,
    screenshots: Option<bool>,
    path: Option<PathBuf>,
) -> R<Option<ExportResult>> {
    let profile = state.profile(&profile_id)?;
    let format = format.unwrap_or_else(|| "mrpack".to_string());
    let (title, file_name, filter, ext) = match format.as_str() {
        "mrpack" => ("Modpack olarak kaydet", format!("{}.mrpack", profile.name), "Modrinth modpack", "mrpack"),
        "curseforge" => ("CurseForge modpack olarak kaydet", format!("{}.zip", profile.name), "CurseForge modpack", "zip"),
        "backup" => ("Profili yedekle", format!("{}.keykus.zip", profile.name), "Keykus yedeği", "zip"),
        _ => return Err("Bilinmeyen biçim".into()),
    };
    let target = match path {
        Some(p) => p,
        None => {
            let picked = rfd::AsyncFileDialog::new()
                .set_title(title)
                .set_file_name(mods::safe_name(&file_name))
                .add_filter(filter, &[ext])
                .save_file()
                .await;
            match picked {
                Some(f) => f.path().to_path_buf(),
                None => return Ok(None),
            }
        }
    };
    let info = modpack::ExportInfo {
        name: profile.name.clone(),
        game: profile.version.clone(),
        loader: profile.loader,
        loader_version: profile.loader_version.clone(),
    };
    let instance = state.paths.instance(&profile.id);
    let (linked, bundled) = match format.as_str() {
        "curseforge" => {
            let t = target.clone();
            tokio::task::spawn_blocking(move || modpack::export_curseforge(&instance, &t, &info)).await.map_err(text_err)?.map_err(err)?
        }
        "backup" => {
            let backup = modpack::BackupProfile {
                name: profile.name.clone(),
                version: profile.version.clone(),
                loader: profile.loader,
                loader_version: profile.loader_version.clone(),
                memory_mb: profile.memory_mb,
                icon: if profile.icon.starts_with("img:") { String::new() } else { profile.icon.clone() },
                jvm_args: profile.jvm_args.clone(),
                width: profile.width,
                height: profile.height,
                fullscreen: profile.fullscreen,
                group: profile.group.clone(),
                notes: profile.notes.clone(),
                join_server: profile.join_server.clone(),
                pack: profile.pack.clone(),
                play_seconds: profile.play_seconds,
            };
            let icon = icon_bytes(&state.paths, &profile.icon);
            let opts = modpack::BackupOptions { worlds: worlds.unwrap_or(true), screenshots: screenshots.unwrap_or(false) };
            let t = target.clone();
            let files = tokio::task::spawn_blocking(move || {
                modpack::export_backup(&instance, &t, &backup, icon.as_ref().map(|(e, b)| (e.as_str(), b.as_slice())), &opts)
            })
            .await
            .map_err(text_err)?
            .map_err(err)?;
            (files, 0)
        }
        _ => modpack::export(&state.net, &instance, &target, info).await.map_err(err)?,
    };
    Ok(Some(ExportResult { path: target.to_string_lossy().into_owned(), linked, bundled }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackUpdate {
    version: String,
    name: String,
}

#[tauri::command]
pub async fn pack_check_update(state: State<'_, App>, profile_id: String) -> R<Option<PackUpdate>> {
    let profile = state.profile(&profile_id)?;
    let Some(pack) = profile.pack else { return Ok(None) };
    let Some(source) = pack.source else { return Ok(None) };
    // Only updates for the same game version: jumping versions would break existing worlds.
    let mut parts = parts_for(&state, None, Kind::Modpack)?;
    parts.game = profile.version.clone();
    let ctx = ctx!(state, parts, Kind::Modpack);
    let files = catalog::versions(&ctx, source, &pack.project).await.map_err(err)?;
    Ok(catalog::pick_best(&files)
        .filter(|f| f.id != pack.version)
        .map(|f| PackUpdate { version: f.id.clone(), name: f.name.clone() }))
}

// ---- Importing from other launchers ----------------------------------------

#[tauri::command]
pub async fn import_scan() -> R<Vec<Found>> {
    tokio::task::spawn_blocking(importer::scan).await.map_err(text_err)
}

async fn run_import(app: AppHandle, profile_id: String, found: Found) -> anyhow::Result<SetupDone> {
    let report = progress_reporter(&app, &profile_id);
    let state = app.state::<App>();
    stage(&report, "Profil taşınıyor");

    let mut game = found.game.clone();
    if game.is_empty() {
        let list = game::manifest(&state.net, &state.paths).await.context("sürüm listesi alınamadı")?;
        game = list.iter().find(|v| v.kind == "release").map(|v| v.id.clone()).unwrap_or_default();
    }
    let loader_version = match (found.loader, found.loader_version.clone()) {
        (Loader::Vanilla, _) => None,
        (_, Some(v)) => Some(v),
        (loader, None) => Some(game::latest_loader(&state.net, loader, &game).await?),
    };

    let (from, to) = (found.clone(), state.paths.instance(&profile_id));
    tokio::task::spawn_blocking(move || importer::import(&from, &to)).await??;

    state.write(|d| {
        if let Some(p) = d.profiles.iter_mut().find(|p| p.id == profile_id) {
            p.version = game.clone();
            p.loader = found.loader;
            p.loader_version = loader_version.clone();
        }
    })
    .map_err(|e| anyhow!(e))?;

    stage(&report, "Modlar tanınıyor");
    let key = state.cf_key();
    let dir = state.paths.mods(&profile_id);
    let ctx = Ctx { net: &state.net, cf_key: &key, dir: &dir, game: &game, loader: found.loader, kind: Kind::Mod, host: None };
    let _ = catalog::identify(&ctx).await;

    Ok(SetupDone { profile_id, name: found.name, ..Default::default() })
}

#[tauri::command]
pub fn import_run(app: AppHandle, state: State<'_, App>, found: Found) -> R<String> {
    let id = store::new_id();
    let profile = Profile {
        id: id.clone(),
        name: found.name.clone(),
        icon: "history".to_string(),
        loader: found.loader,
        ..Default::default()
    };
    state.write(|d| {
        d.selected_profile = Some(id.clone());
        d.profiles.push(profile);
    })?;
    let cancel = claim(&state, &id)?;
    let work = run_import(app.clone(), id.clone(), found);
    spawn_setup(app.clone(), id.clone(), cancel, true, work);
    Ok(id)
}

// ---- Worlds ----------------------------------------------------------------

#[tauri::command]
pub async fn worlds_list(state: State<'_, App>, profile_id: String) -> R<Vec<worlds::World>> {
    let saves = state.paths.saves(&profile_id);
    tokio::task::spawn_blocking(move || worlds::list(&saves)).await.map_err(text_err)
}

#[tauri::command]
pub fn worlds_open(state: State<'_, App>, profile_id: String, folder: String) -> R<()> {
    let dir = worlds::resolve(&state.paths.saves(&profile_id), &folder).map_err(err)?;
    open_in_explorer(&dir)
}

#[tauri::command]
pub fn worlds_delete(state: State<'_, App>, profile_id: String, folder: String) -> R<()> {
    if state.running.lock().unwrap().contains_key(&profile_id) {
        return Err("Oyun açıkken dünya silinemez".into());
    }
    worlds::delete(&state.paths.saves(&profile_id), &folder).map_err(err)
}

#[tauri::command]
pub fn worlds_rename(state: State<'_, App>, profile_id: String, folder: String, name: String) -> R<()> {
    if state.running.lock().unwrap().contains_key(&profile_id) {
        return Err("Oyun açıkken dünyanın adı değiştirilemez".into());
    }
    worlds::rename(&state.paths.saves(&profile_id), &folder, &name).map_err(err)
}

#[tauri::command]
pub async fn worlds_backup(state: State<'_, App>, profile_id: String, folder: String) -> R<worlds::Backup> {
    let (saves, dir) = (state.paths.saves(&profile_id), state.paths.backups(&profile_id));
    tokio::task::spawn_blocking(move || worlds::backup(&saves, &folder, &dir))
        .await
        .map_err(text_err)?
        .map_err(err)
}

#[tauri::command]
pub fn worlds_backups(state: State<'_, App>, profile_id: String) -> Vec<worlds::Backup> {
    worlds::list_backups(&state.paths.backups(&profile_id))
}

#[tauri::command]
pub async fn worlds_restore(state: State<'_, App>, profile_id: String, file: String) -> R<String> {
    let (saves, dir) = (state.paths.saves(&profile_id), state.paths.backups(&profile_id));
    tokio::task::spawn_blocking(move || worlds::restore(&dir, &file, &saves))
        .await
        .map_err(text_err)?
        .map_err(err)
}

#[tauri::command]
pub fn worlds_backup_delete(state: State<'_, App>, profile_id: String, file: String) -> R<()> {
    worlds::delete_backup(&state.paths.backups(&profile_id), &file).map_err(err)
}

// ---- Servers ---------------------------------------------------------------

#[tauri::command]
pub fn servers_list(state: State<'_, App>, profile_id: String) -> Vec<servers::Server> {
    servers::list(&state.paths.servers_dat(&profile_id))
}

#[tauri::command]
pub fn servers_add(state: State<'_, App>, profile_id: String, name: String, address: String) -> R<()> {
    std::fs::create_dir_all(state.paths.instance(&profile_id)).map_err(text_err)?;
    servers::add(&state.paths.servers_dat(&profile_id), &name, &address).map_err(err)
}

#[tauri::command]
pub fn servers_update(state: State<'_, App>, profile_id: String, old_address: String, name: String, address: String, textures: Option<bool>) -> R<()> {
    servers::update(&state.paths.servers_dat(&profile_id), &old_address, &name, &address, textures).map_err(err)
}

#[tauri::command]
pub fn servers_move(state: State<'_, App>, profile_id: String, address: String, index: usize) -> R<()> {
    servers::move_to(&state.paths.servers_dat(&profile_id), &address, index).map_err(err)
}

#[tauri::command]
pub fn servers_remove(state: State<'_, App>, profile_id: String, address: String) -> R<()> {
    servers::remove(&state.paths.servers_dat(&profile_id), &address).map_err(err)
}

#[tauri::command]
pub async fn server_ping(address: String) -> R<servers::Status> {
    servers::ping(&address).await.map_err(err)
}

// ---- Screenshots -----------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
    file: String,
    at: u64,
}

#[tauri::command]
pub async fn screenshots_list(state: State<'_, App>, profile_id: String) -> R<Vec<Screenshot>> {
    let dir = state.paths.screenshots(&profile_id);
    tokio::task::spawn_blocking(move || {
        let mut out: Vec<Screenshot> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let file = e.file_name().to_string_lossy().into_owned();
                if !(file.ends_with(".png") || file.ends_with(".jpg")) {
                    return None;
                }
                let at = e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
                Some(Screenshot { file, at })
            })
            .collect();
        out.sort_by_key(|s| std::cmp::Reverse(s.at));
        out
    })
    .await
    .map_err(text_err)
}

#[tauri::command]
pub fn screenshots_delete(state: State<'_, App>, profile_id: String, file: String) -> R<()> {
    if Path::new(&file).file_name().and_then(|n| n.to_str()) != Some(file.as_str()) {
        return Err("Geçersiz dosya adı".into());
    }
    std::fs::remove_file(state.paths.screenshots(&profile_id).join(file)).map_err(text_err)
}

fn screenshot_path(state: &App, profile_id: &str, file: &str) -> R<PathBuf> {
    if Path::new(file).file_name().and_then(|n| n.to_str()) != Some(file) {
        return Err("Geçersiz dosya adı".into());
    }
    let path = state.paths.screenshots(profile_id).join(file);
    if !path.is_file() {
        return Err("Görüntü bulunamadı".into());
    }
    Ok(path)
}

#[tauri::command]
pub fn screenshot_wallpaper(state: State<'_, App>, profile_id: String, file: String) -> R<()> {
    let path = screenshot_path(&state, &profile_id, &file)?;
    extras::set_wallpaper(&state.paths, &path).map_err(err)
}

#[tauri::command]
pub fn screenshot_reveal(state: State<'_, App>, profile_id: String, file: String) -> R<()> {
    let path = screenshot_path(&state, &profile_id, &file)?;
    // Explorer parses its own command line: the path must be quoted after the comma, not around the whole switch.
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn().map_err(text_err)?;
    Ok(())
}

// ---- Game settings and active packs ---------------------------------------

fn not_running(state: &App, profile_id: &str) -> R<()> {
    if state.running.lock().unwrap().contains_key(profile_id) {
        return Err("Oyun açıkken değiştirilemez: oyun kapanırken kendi ayarlarını yazar".into());
    }
    Ok(())
}

#[tauri::command]
pub fn options_read(state: State<'_, App>, profile_id: String) -> R<options::Options> {
    state.profile(&profile_id)?;
    Ok(options::read(&state.paths.instance(&profile_id)))
}

#[tauri::command]
pub fn options_write(state: State<'_, App>, profile_id: String, changes: std::collections::BTreeMap<String, String>) -> R<()> {
    state.profile(&profile_id)?;
    not_running(&state, &profile_id)?;
    let language = state.read(|d| d.settings.game_language.clone());
    options::write(&state.paths.instance(&profile_id), &changes, &language).map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PacksActive {
    resource: Vec<String>,
    shader: options::ShaderState,
}

#[tauri::command]
pub async fn packs_active(state: State<'_, App>, profile_id: String) -> R<PacksActive> {
    state.profile(&profile_id)?;
    let dir = state.paths.instance(&profile_id);
    tokio::task::spawn_blocking(move || PacksActive { resource: options::active_resource_packs(&dir), shader: options::shader_state(&dir) })
        .await
        .map_err(text_err)
}

/// Resource packs can be on together; for shaders `on` picks this one and off turns shaders off.
#[tauri::command]
pub fn pack_set_active(state: State<'_, App>, profile_id: String, kind: Kind, file: String, on: bool) -> R<()> {
    state.profile(&profile_id)?;
    not_running(&state, &profile_id)?;
    let dir = state.paths.instance(&profile_id);
    match kind {
        Kind::ResourcePack => {
            let language = state.read(|d| d.settings.game_language.clone());
            options::set_resource_pack(&dir, &file, on, &language).map_err(err)
        }
        Kind::Shader => options::set_shader(&dir, on.then_some(file.as_str())).map_err(err),
        _ => Err("Bu içerik oyunda seçilmez".into()),
    }
}

#[tauri::command]
pub async fn catalog_changelog(state: State<'_, App>, source: Source, project: String, version: String) -> R<String> {
    let key = state.cf_key();
    catalog::changelog(&state.net, &key, source, &project, &version).await.map_err(err)
}

/// Copies a picture into the launcher for use as a profile icon; returns the `img:` icon name.
#[tauri::command]
pub async fn profile_icon_pick(state: State<'_, App>, path: Option<PathBuf>) -> R<Option<String>> {
    let source = match path {
        Some(p) => p,
        None => match rfd::AsyncFileDialog::new()
            .set_title("Profil görseli seç")
            .add_filter("Görsel", &["png", "jpg", "jpeg", "webp", "gif"])
            .pick_file()
            .await
        {
            Some(f) => f.path().to_path_buf(),
            None => return Ok(None),
        },
    };
    let bytes = std::fs::read(&source).map_err(text_err)?;
    let ext = match extras::image_kind(&bytes) {
        Some("image/png") => "png",
        Some("image/jpeg") => "jpg",
        Some("image/webp") => "webp",
        Some("image/gif") => "gif",
        _ => return Err("Bu dosya bir görsel değil".into()),
    };
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("Görsel çok büyük, en fazla 4 MB olabilir".into());
    }
    extras::save_profile_icon(&state.paths, ext, &bytes).map(Some).map_err(err)
}

/// Saves text the page put together (a mod list, say) where the player chooses. `path` is for tests.
#[tauri::command]
pub async fn save_text(title: String, file_name: String, extension: String, content: String, path: Option<PathBuf>) -> R<Option<String>> {
    if !extension.chars().all(|c| c.is_ascii_alphanumeric()) || extension.is_empty() || extension.len() > 8 {
        return Err("Geçersiz uzantı".into());
    }
    let target = match path {
        Some(p) => p,
        None => match rfd::AsyncFileDialog::new()
            .set_title(&title)
            .set_file_name(mods::safe_name(&file_name))
            .add_filter(extension.to_uppercase(), &[extension.as_str()])
            .save_file()
            .await
        {
            Some(f) => f.path().to_path_buf(),
            None => return Ok(None),
        },
    };
    std::fs::write(&target, content).map_err(text_err)?;
    Ok(Some(target.to_string_lossy().into_owned()))
}

// ---- Logs and history ------------------------------------------------------

#[tauri::command]
pub fn history_list(state: State<'_, App>, profile_id: String) -> Vec<Session> {
    state.read(|d| {
        d.history.iter().rev().filter(|s| s.profile_id == profile_id).cloned().collect()
    })
}

#[tauri::command]
pub fn crash_reports(state: State<'_, App>, profile_id: String) -> Vec<crash::ReportFile> {
    crash::list_reports(&state.paths.instance(&profile_id))
}

fn analysis_context<'a>(state: &App, profile: &Profile, settings: &Settings, mods: &'a [mods::LocalMod]) -> crash::Context<'a> {
    crash::Context {
        memory_mb: if profile.memory_mb > 0 { profile.memory_mb } else { settings.memory_mb },
        total_memory_mb: state.total_memory_mb,
        custom_java: !profile.java_path.trim().is_empty() || !settings.java_path.trim().is_empty(),
        custom_jvm_args: !profile.jvm_args.trim().is_empty() || !settings.jvm_args.trim().is_empty(),
        mods,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CrashView {
    text: String,
    findings: Vec<Finding>,
}

#[tauri::command]
pub fn crash_read(state: State<'_, App>, profile_id: String, name: String) -> R<CrashView> {
    let profile = state.profile(&profile_id)?;
    let path = crash::resolve_report(&state.paths.instance(&profile_id), &name).ok_or("Geçersiz dosya adı")?;
    let text = String::from_utf8_lossy(&std::fs::read(path).map_err(text_err)?).into_owned();
    let settings = state.read(|d| d.settings.clone());
    let list = mods::list(&state.paths.mods(&profile_id), Kind::Mod);
    let findings = crash::analyze(&text, &analysis_context(&state, &profile, &settings, &list));
    Ok(CrashView { text, findings })
}

const LOG_SHARE_ENDPOINT: &str = "https://api.mclo.gs/1/log";

/// Publishes a log so it can be shown to someone helping; only runs when the player asks.
#[tauri::command]
pub async fn log_share(state: State<'_, App>, text: String) -> R<String> {
    let endpoint = std::env::var("KEYKUS_LOG_SHARE_URL").unwrap_or_else(|_| LOG_SHARE_ENDPOINT.to_string());
    let res: Value = state.net.post_form(&endpoint, &[("content", text.as_str())]).await.map_err(err)?;
    res["url"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| res["error"].as_str().unwrap_or("Log paylaşılamadı").to_string())
}

// ---- Play ------------------------------------------------------------------

struct RunEnd {
    code: i32,
    crashed: bool,
    findings: Vec<Finding>,
    report: Option<String>,
}

const LOG_MEMORY: usize = 4000;

async fn run_profile(
    app: AppHandle,
    profile: Profile,
    account: Account,
    settings: Settings,
    quick: Option<QuickPlay>,
    repair: bool,
    started: Arc<Mutex<Option<Instant>>>,
) -> anyhow::Result<RunEnd> {
    let (net, paths) = {
        let state = app.state::<App>();
        (state.net.clone(), state.paths.clone())
    };
    let report = progress_reporter(&app, &profile.id);
    let quick = quick.or_else(|| {
        let server = profile.join_server.trim();
        (!repair && !server.is_empty()).then(|| QuickPlay::Server(server.to_string()))
    });

    if settings.auto_backup && !repair {
        stage(&report, "Dünya yedekleniyor");
        let (saves, dir) = (paths.saves(&profile.id), paths.backups(&profile.id));
        // A failed backup must not keep the player out of the game.
        let _ = tokio::task::spawn_blocking(move || worlds::auto_backup(&saves, &dir)).await;
    }

    let prepared = game::prepare(&net, &paths, &profile, &settings, &report, repair).await?;

    let recent: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::with_capacity(LOG_MEMORY)));
    let log: Arc<dyn Fn(String) + Send + Sync> = {
        let (app, id, recent) = (app.clone(), profile.id.clone(), recent.clone());
        Arc::new(move |line: String| {
            {
                let mut buffer = recent.lock().unwrap();
                if buffer.len() == LOG_MEMORY {
                    buffer.pop_front();
                }
                buffer.push_back(line.clone());
            }
            let _ = app.emit("game-log", (id.clone(), line));
        })
    };

    // Skins are a nicety; if the agent can't be set up the game still starts.
    let signed_in = if account.kind == AccountKind::Offline {
        None
    } else {
        stage(&report, "Oturum açılıyor");
        let client = app.state::<App>().ms_client();
        Some(auth::session(&net, &paths, &account, &client).await?)
    };
    let skin_session = if account.kind != AccountKind::Offline {
        None
    } else {
        match skins::start(&net, &paths, &account, log.clone()).await {
            Ok(session) => session,
            Err(e) => {
                log(format!("[Keykus] Skin başlatılamadı: {e:#}"));
                None
            }
        }
    };
    let extras = LaunchExtras {
        quick,
        agent_args: signed_in.as_ref().map(|s| s.agent_args.clone())
            .or_else(|| skin_session.as_ref().map(|s| s.jvm_args.clone()))
            .unwrap_or_default(),
        session: signed_in.map(|s| s.auth),
    };
    let cmd = game::build_command(&prepared, &profile, &account, &settings, &extras)?;
    let game_dir = cmd.cwd.clone();
    let hook_env = game::hook_env(&profile, &cmd);
    let hook_log = {
        let log = log.clone();
        move |line: String| log(line)
    };
    if !profile.pre_launch.trim().is_empty() {
        stage(&report, "Başlatma komutu çalışıyor");
        let code = game::run_hook(&profile.pre_launch, &hook_env, &game_dir, hook_log.clone()).await?;
        if code != 0 {
            anyhow::bail!("Başlatma öncesi komut hata verdi (çıkış kodu {code})");
        }
    }

    emit_state(&app, &profile.id, "running", None);
    if settings.hide_on_launch {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.hide();
        }
    }

    *started.lock().unwrap() = Some(Instant::now());
    let launched_at = SystemTime::now();
    let on_line = {
        let log = log.clone();
        move |line: String| log(line)
    };
    let code = game::run(cmd, on_line).await?;
    drop(skin_session);
    if !profile.post_exit.trim().is_empty() {
        // The game has already ended; a failing script shouldn't look like a crash.
        if let Err(e) = game::run_hook(&profile.post_exit, &hook_env, &game_dir, hook_log).await {
            log(format!("[Keykus] Kapanış komutu çalışmadı: {e:#}"));
        }
    }

    let report_file = crash::newest_report(&game_dir, launched_at);
    let crashed = code != 0 || report_file.is_some();
    let mut findings = Vec::new();
    if crashed {
        let mut text = recent.lock().unwrap().iter().cloned().collect::<Vec<_>>().join("\n");
        if let Some(file) = &report_file {
            text.push('\n');
            text.push_str(&String::from_utf8_lossy(&std::fs::read(file).unwrap_or_default()));
        }
        let state = app.state::<App>();
        let dir = paths.mods(&profile.id);
        let list = tokio::task::spawn_blocking(move || mods::list(&dir, Kind::Mod)).await.unwrap_or_default();
        findings = crash::analyze(&text, &analysis_context(&state, &profile, &settings, &list));
    }
    let report = report_file.map(|f| {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if f.parent().and_then(Path::file_name).is_some_and(|d| d == "crash-reports") {
            format!("crash-reports/{name}")
        } else {
            name
        }
    });
    Ok(RunEnd { code, crashed, findings, report })
}

#[tauri::command]
pub fn play(app: AppHandle, state: State<'_, App>, profile_id: String, quick: Option<QuickPlay>, repair: Option<bool>) -> R<()> {
    let profile = state.profile(&profile_id)?;
    let (account, settings) = state.read(|d| {
        let account = d.accounts.iter().find(|a| Some(&a.id) == d.selected_account.as_ref()).cloned();
        (account, d.settings.clone())
    });
    let account = account.ok_or("Önce bir hesapla giriş yap")?;

    let cancel = claim(&state, &profile_id)?;
    state.write(|d| {
        if let Some(p) = d.profiles.iter_mut().find(|p| p.id == profile_id) {
            p.last_played = store::now_secs();
        }
    })?;

    emit_state(&app, &profile_id, "preparing", None);
    let repair = repair.unwrap_or(false);
    tauri::async_runtime::spawn(async move {
        let started = Arc::new(Mutex::new(None));
        let flow = run_profile(app.clone(), profile.clone(), account, settings.clone(), quick, repair, started.clone());
        let result = tokio::select! {
            r = flow => Some(r),
            _ = cancel => None,
        };

        let handle = app.state::<App>();
        handle.running.lock().unwrap().remove(&profile.id);

        let seconds = started.lock().unwrap().take().map_or(0, |s: Instant| s.elapsed().as_secs());
        let (outcome, code) = match &result {
            None => ("stopped", None),
            Some(Ok(end)) if end.crashed => ("crashed", Some(end.code)),
            Some(Ok(end)) => ("ok", Some(end.code)),
            Some(Err(_)) => ("error", None),
        };
        let _ = handle.write(|d| {
            if let Some(p) = d.profiles.iter_mut().find(|p| p.id == profile.id) {
                p.play_seconds += seconds;
            }
            d.push_session(Session { profile_id: profile.id.clone(), at: store::now_secs(), seconds, outcome: outcome.to_string(), code });
        });

        match result {
            None => emit_state(&app, &profile.id, "stopped", None),
            Some(Ok(end)) if !end.crashed => emit_state(&app, &profile.id, "stopped", None),
            Some(Ok(end)) => {
                let _ = app.emit("game-state", GameState {
                    profile_id: profile.id.clone(),
                    state: "crashed",
                    message: None,
                    findings: end.findings,
                    report: end.report,
                });
            }
            Some(Err(e)) => emit_state(&app, &profile.id, "error", Some(err(e))),
        }

        let idle = handle.running.lock().unwrap().is_empty() && !handle.hosts.any_live();
        if idle && handle.quit_when_idle.load(Ordering::Relaxed) {
            app.exit(0);
        } else if settings.hide_on_launch {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub fn stop(state: State<'_, App>, profile_id: String) {
    if let Some(tx) = state.running.lock().unwrap().remove(&profile_id) {
        let _ = tx.send(());
    }
}

// ---- World files, Java, misc ------------------------------------------------

#[tauri::command]
pub async fn worlds_import(state: State<'_, App>, profile_id: String) -> R<Option<String>> {
    let Some(file) = rfd::AsyncFileDialog::new().set_title("Dünya zip dosyası seç").add_filter("Zip", &["zip"]).pick_file().await else {
        return Ok(None);
    };
    let (path, saves) = (file.path().to_path_buf(), state.paths.saves(&profile_id));
    tokio::task::spawn_blocking(move || worlds::import_zip(&path, &saves))
        .await
        .map_err(text_err)?
        .map(Some)
        .map_err(err)
}

#[tauri::command]
pub async fn worlds_copy(state: State<'_, App>, profile_id: String, folder: String, target_id: String) -> R<String> {
    let (saves, other) = (state.paths.saves(&profile_id), state.paths.saves(&target_id));
    tokio::task::spawn_blocking(move || worlds::copy_to(&saves, &folder, &other)).await.map_err(text_err)?.map_err(err)
}

#[tauri::command]
pub async fn worlds_export(state: State<'_, App>, profile_id: String, folder: String) -> R<bool> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Dünyayı kaydet")
        .set_file_name(format!("{folder}.zip"))
        .add_filter("Zip", &["zip"])
        .save_file()
        .await
    else {
        return Ok(false);
    };
    let (target, saves) = (file.path().to_path_buf(), state.paths.saves(&profile_id));
    tokio::task::spawn_blocking(move || worlds::export_zip(&saves, &folder, &target)).await.map_err(text_err)?.map_err(err)?;
    Ok(true)
}

#[tauri::command]
pub fn datapacks_list(state: State<'_, App>, profile_id: String, folder: String) -> R<Vec<worlds::DataPack>> {
    worlds::list_datapacks(&state.paths.saves(&profile_id), &folder).map_err(err)
}

#[tauri::command]
pub async fn datapacks_pick(state: State<'_, App>, profile_id: String, folder: String) -> R<usize> {
    let Some(files) = rfd::AsyncFileDialog::new().set_title("Veri paketi seç").add_filter("Zip", &["zip"]).pick_files().await else {
        return Ok(0);
    };
    let saves = state.paths.saves(&profile_id);
    for file in &files {
        worlds::add_datapack(&saves, &folder, file.path()).map_err(err)?;
    }
    Ok(files.len())
}

#[tauri::command]
pub fn datapacks_remove(state: State<'_, App>, profile_id: String, folder: String, file: String) -> R<()> {
    worlds::remove_datapack(&state.paths.saves(&profile_id), &folder, &file).map_err(err)
}

#[tauri::command]
pub fn profile_notes(state: State<'_, App>, id: String, notes: String) -> R<()> {
    state.write(|d| {
        if let Some(p) = d.profiles.iter_mut().find(|p| p.id == id) {
            p.notes = notes;
        }
    })
}

#[tauri::command]
pub async fn java_find() -> R<Vec<extras::JavaInstall>> {
    tokio::task::spawn_blocking(extras::find_java).await.map_err(text_err)
}

#[tauri::command]
pub async fn wallpaper_pick(state: State<'_, App>) -> R<bool> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Arka plan görseli seç")
        .add_filter("Görsel", &["png", "jpg", "jpeg", "webp", "gif"])
        .pick_file()
        .await
    else {
        return Ok(false);
    };
    extras::set_wallpaper(&state.paths, file.path()).map_err(err)?;
    Ok(true)
}

#[tauri::command]
pub fn win_set_zoom(window: WebviewWindow, zoom: f64) {
    let _ = window.set_zoom(zoom.clamp(0.75, 1.5));
}

const STEVE_TEXTURE: &str = "https://textures.minecraft.net/texture/1a4af718455d4aab528e7a61f86fa25e6a369d1768dcb13f7df319a713eb810b";

/// Before any version has been downloaded there is no game file to read Steve from.
#[tauri::command]
pub async fn steve_ensure(state: State<'_, App>) -> R<()> {
    let paths = state.paths.clone();
    let found = tokio::task::spawn_blocking({
        let paths = paths.clone();
        move || gameart::steve(&paths).is_some()
    })
    .await
    .map_err(text_err)?;
    if found {
        return Ok(());
    }
    let bytes = state.net.bytes(STEVE_TEXTURE).await.map_err(err)?;
    if extras::image_kind(&bytes) != Some("image/png") {
        return Err("Steve dokusu alınamadı".into());
    }
    std::fs::create_dir_all(paths.meta()).map_err(text_err)?;
    std::fs::write(paths.meta().join("steve.png"), bytes).map_err(text_err)
}

#[tauri::command]
pub async fn system_info() -> R<crate::system::SystemInfo> {
    tokio::task::spawn_blocking(crate::system::read).await.map_err(text_err)
}

#[tauri::command]
pub async fn hardware_photo(state: State<'_, App>, part: String, name: String) -> R<Option<hardware::Photo>> {
    if !state.read(|d| d.settings.hardware_photos) {
        return Ok(None);
    }
    let key = state.image_key();
    hardware::photo(&state.net, &state.paths, &hardware::Endpoints::default(), &key, &part, &name, true).await.map_err(err)
}

const PHOTO_WINDOW: &str = "part-photos";
const PHOTO_PAGE_SCRIPT: &str = r#"(function () {
  if (window.top !== window || !/(^|\.)bing\.com$/.test(location.hostname)) return;
  document.addEventListener('click', function (e) {
    var tile = e.target.closest && e.target.closest('a.iusc');
    if (!tile) return;
    var data;
    try { data = JSON.parse(tile.getAttribute('m')); } catch (_) { return; }
    if (!data || !data.murl) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    location.href = 'https://keykus.invalid/part?url=' + encodeURIComponent(data.murl);
  }, true);
  document.addEventListener('DOMContentLoaded', function () {
    var bar = document.createElement('div');
    bar.textContent = 'Kendi parçanın fotoğrafına tıkla, launcher onu kullanır.';
    bar.style.cssText = 'position:fixed;left:0;right:0;bottom:0;z-index:2147483647;padding:12px;text-align:center;font:600 14px Segoe UI,sans-serif;color:#fff;background:#1c7c33';
    document.body.appendChild(bar);
  });
})();"#;

/// Opens an image search in a window of its own; the picture the player clicks becomes the photo.
#[tauri::command]
pub async fn hardware_find(app: AppHandle, state: State<'_, App>, part: String, name: String) -> R<()> {
    if let Some(open) = app.get_webview_window(PHOTO_WINDOW) {
        let _ = open.destroy();
    }
    let base = std::env::var("KEYKUS_PHOTO_SEARCH").unwrap_or_else(|_| "https://www.bing.com/images/search".to_string());
    let address = format!("{base}?q={}", urlencoding::encode(&hardware::search_terms(&part, &name)));
    let url: tauri::Url = address.parse().map_err(text_err)?;
    let handle = app.clone();
    WebviewWindowBuilder::new(&app, PHOTO_WINDOW, WebviewUrl::External(url))
        .title("Fotoğraf seç")
        .inner_size(1040.0, 720.0)
        .center()
        .data_directory(state.paths.webview())
        .initialization_script(PHOTO_PAGE_SCRIPT)
        .on_navigation(move |url| {
            if url.host_str() != Some(APPLY_HOST) {
                return true;
            }
            let Some(picked) = url.query_pairs().find_map(|(k, v)| (k == "url").then(|| v.into_owned())) else { return false };
            let (handle, part, name) = (handle.clone(), part.clone(), name.clone());
            tauri::async_runtime::spawn(async move {
                let state = handle.state::<App>();
                match hardware::fetch_chosen(&state.net, &state.paths, &name, &picked).await {
                    Ok(photo) => {
                        let _ = handle.emit("hardware-picked", serde_json::json!({ "part": part, "photo": photo }));
                        if let Some(window) = handle.get_webview_window(PHOTO_WINDOW) {
                            let _ = window.destroy();
                        }
                    }
                    Err(e) => {
                        let _ = handle.emit("hardware-failed", err(e));
                    }
                }
            });
            false
        })
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()
        .map_err(text_err)?;
    Ok(())
}

#[tauri::command]
pub fn hardware_retry(state: State<'_, App>) {
    hardware::retry_missing(&state.paths);
}

#[tauri::command]
pub async fn hardware_pick(state: State<'_, App>, name: String) -> R<Option<hardware::Photo>> {
    let Some(file) = rfd::AsyncFileDialog::new().set_title("Fotoğraf seç").add_filter("Görsel", &["png", "jpg", "jpeg", "webp"]).pick_file().await else {
        return Ok(None);
    };
    hardware::set_own(&state.paths, &name, file.path()).map(Some).map_err(err)
}

#[tauri::command]
pub fn hardware_clear(state: State<'_, App>, name: String) -> R<()> {
    hardware::clear(&state.paths, &name).map_err(err)
}

#[tauri::command]
pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command]
pub fn open_screenshots(state: State<'_, App>, profile_id: String) -> R<()> {
    open_in_explorer(&state.paths.screenshots(&profile_id))
}

// ---- News, config files, disk ----------------------------------------------

#[tauri::command]
pub async fn news_list(state: State<'_, App>) -> R<Vec<extras::NewsItem>> {
    extras::news(&state.net, &state.paths).await.map_err(err)
}

#[tauri::command]
pub async fn news_read(state: State<'_, App>, path: String) -> R<String> {
    extras::read_news(&state.net, &path).await.map_err(err)
}

#[tauri::command]
pub async fn config_list(state: State<'_, App>, profile_id: String) -> R<Vec<extras::ConfigFile>> {
    let dir = state.paths.instance(&profile_id);
    tokio::task::spawn_blocking(move || extras::list_configs(&dir)).await.map_err(text_err)
}

#[tauri::command]
pub fn config_read(state: State<'_, App>, profile_id: String, file: String) -> R<String> {
    extras::read_config(&state.paths.instance(&profile_id), &file).map_err(err)
}

#[tauri::command]
pub fn config_write(state: State<'_, App>, profile_id: String, file: String, text: String) -> R<()> {
    extras::write_config(&state.paths.instance(&profile_id), &file, &text).map_err(err)
}

#[tauri::command]
pub async fn storage_info(state: State<'_, App>) -> R<extras::Storage> {
    let (paths, profiles) = (state.paths.clone(), state.read(|d| d.profiles.clone()));
    tokio::task::spawn_blocking(move || extras::storage(&paths, &profiles)).await.map_err(text_err)
}

#[tauri::command]
pub async fn storage_clean(state: State<'_, App>) -> R<u64> {
    if !state.running.lock().unwrap().is_empty() {
        return Err("Oyun açıkken temizlik yapılamaz".into());
    }
    let (paths, profiles) = (state.paths.clone(), state.read(|d| d.profiles.clone()));
    tokio::task::spawn_blocking(move || extras::clean_unused(&paths, &profiles))
        .await
        .map_err(text_err)?
        .map_err(err)
}

#[tauri::command]
pub fn profile_pin(state: State<'_, App>, id: String, pinned: bool) -> R<()> {
    state.write(|d| {
        if let Some(p) = d.profiles.iter_mut().find(|p| p.id == id) {
            p.pinned = pinned;
        }
    })
}

/// Turns every file in a content folder on or off; returns how many changed.
#[tauri::command]
pub fn mods_set_all(state: State<'_, App>, profile_id: String, kind: Kind, enabled: bool) -> R<usize> {
    let dir = state.paths.content(&profile_id, kind);
    let changing: Vec<String> = mods::list(&dir, kind).into_iter().filter(|m| m.enabled != enabled).map(|m| m.file).collect();
    for file in &changing {
        mods::toggle(&dir, file).map_err(err)?;
    }
    Ok(changing.len())
}

#[tauri::command]
pub fn open_content_folder(state: State<'_, App>, profile_id: String, kind: Kind) -> R<()> {
    open_in_explorer(&state.paths.content(&profile_id, kind))
}

// ---- Window ----------------------------------------------------------------

fn remember_window(window: &WebviewWindow, state: &App) {
    let maximized = window.is_maximized().unwrap_or(false);
    let scale = window.scale_factor().unwrap_or(1.0);
    let current = match (window.outer_position(), window.inner_size()) {
        (Ok(position), Ok(size)) => {
            let size = size.to_logical::<f64>(scale);
            Some(WindowState { x: position.x, y: position.y, width: size.width as u32, height: size.height as u32, maximized })
        }
        _ => None,
    };
    let _ = state.write(|d| match (maximized, d.settings.window.as_mut()) {
        // A maximized window's own size says nothing about the size to restore to.
        (true, Some(saved)) => saved.maximized = true,
        _ => d.settings.window = current,
    });
}

#[tauri::command]
pub fn win_toggle_maximize(window: WebviewWindow) {
    if window.is_maximized().unwrap_or(false) {
        let _ = window.unmaximize();
    } else {
        let _ = window.maximize();
    }
}

#[tauri::command]
pub fn win_minimize(window: WebviewWindow) {
    let _ = window.minimize();
}

/// With a game running the launcher only hides, so the game keeps its supervisor.
/// A hosted server would be cut off mid-save, so the page asks first.
pub fn close_main(app: &AppHandle, window: &WebviewWindow) {
    let state = app.state::<App>();
    remember_window(window, &state);
    if state.hosts.any_live() {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        let _ = app.emit("close-asked", ());
        return;
    }
    if state.running.lock().unwrap().is_empty() {
        app.exit(0);
    } else {
        state.quit_when_idle.store(true, Ordering::Relaxed);
        let _ = window.hide();
    }
}

#[tauri::command]
pub fn win_close(app: AppHandle, window: WebviewWindow) {
    close_main(&app, &window);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_is_a_shell_link() {
        let dir = std::env::temp_dir().join(format!("keykus-lnk-{}", store::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = std::env::current_exe().unwrap();
        let file = write_shortcut(&exe, "abc", "Modlu: Dünya?", &dir).unwrap();
        assert_eq!(file.file_name().unwrap().to_string_lossy(), "Modlu Dünya.lnk");
        assert_eq!(&std::fs::read(&file).unwrap()[..4], &[0x4c, 0, 0, 0]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn folder_size_counts_nested_files() {
        let dir = std::env::temp_dir().join(format!("keykus-size-{}", store::new_id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("x"), [0u8; 10]).unwrap();
        std::fs::write(dir.join("a").join("y"), [0u8; 5]).unwrap();
        assert_eq!(folder_size(&dir), 15);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
