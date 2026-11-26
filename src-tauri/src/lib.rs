pub mod bedrock;
pub mod catalog;
pub mod commands;
pub mod auth;
pub mod crash;
pub mod extras;
pub mod forge;
pub mod game;
pub mod gameart;
pub mod hardware;
pub mod hostcmd;
pub mod hosting;
pub mod importer;
pub mod modpack;
pub mod mods;
pub mod net;
pub mod options;
pub mod paths;
pub mod precheck;
pub mod servers;
pub mod skins;
pub mod store;
pub mod system;
pub mod worlds;

use net::Net;
use paths::Paths;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use store::{Data, Kind, Profile};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::oneshot;

pub(crate) type R<T> = Result<T, String>;

pub(crate) fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

pub struct App {
    pub(crate) paths: Paths,
    pub(crate) net: Net,
    pub(crate) data: Mutex<Data>,
    pub(crate) running: Mutex<HashMap<String, oneshot::Sender<()>>>,
    pub(crate) quit_when_idle: AtomicBool,
    pub(crate) pending_play: Mutex<Option<String>>,
    pub(crate) total_memory_mb: u32,
    pub(crate) ms_login: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    pub(crate) hosts: hostcmd::Hosts,
}

/// The owned pieces a catalog call borrows from.
pub(crate) struct CtxParts {
    pub game: String,
    pub loader: store::Loader,
    pub dir: std::path::PathBuf,
    pub key: String,
}

impl App {
    pub(crate) fn read<T>(&self, f: impl FnOnce(&Data) -> T) -> T {
        f(&self.data.lock().unwrap())
    }

    pub(crate) fn write<T>(&self, f: impl FnOnce(&mut Data) -> T) -> R<T> {
        let mut data = self.data.lock().unwrap();
        let out = f(&mut data);
        data.save(&self.paths.store()).map_err(err)?;
        Ok(out)
    }

    pub(crate) fn profile(&self, id: &str) -> R<Profile> {
        self.read(|d| d.profiles.iter().find(|p| p.id == id).cloned())
            .ok_or_else(|| "Profil bulunamadı".to_string())
    }

    /// The user's key wins; a key baked in at build time lets a shared exe work out of the box.
    pub(crate) fn cf_key(&self) -> String {
        let own = self.read(|d| d.settings.curseforge_key.trim().to_string());
        if own.is_empty() {
            option_env!("KEYKUS_CF_KEY").unwrap_or("").to_string()
        } else {
            own
        }
    }

    /// As with the CurseForge key: the player's own value wins over one baked in at build time.
    pub(crate) fn ms_client(&self) -> String {
        let own = self.read(|d| d.settings.microsoft_client_id.trim().to_string());
        if own.is_empty() {
            option_env!("KEYKUS_MS_CLIENT_ID").unwrap_or("").to_string()
        } else {
            own
        }
    }

    pub(crate) fn image_key(&self) -> String {
        let own = self.read(|d| d.settings.image_search_key.trim().to_string());
        if own.is_empty() {
            option_env!("KEYKUS_IMAGE_KEY").unwrap_or("").to_string()
        } else {
            own
        }
    }

    pub(crate) fn ctx_parts(&self, profile_id: &str, kind: Kind) -> R<CtxParts> {
        let profile = self.profile(profile_id)?;
        Ok(CtxParts {
            game: profile.version.clone(),
            loader: profile.loader,
            dir: self.paths.content(&profile.id, kind),
            key: self.cf_key(),
        })
    }
}

fn fatal(message: String) -> ! {
    rfd::MessageDialog::new()
        .set_title("Keykus Launcher")
        .set_level(rfd::MessageLevel::Error)
        .set_description(message)
        .show();
    std::process::exit(1)
}

fn play_argument(args: &[String]) -> Option<String> {
    let at = args.iter().position(|a| a == "--play")?;
    args.get(at + 1).cloned()
}

fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && std::path::Path::new(name).file_name().and_then(|n| n.to_str()) == Some(name)
}

/// Local images for the page: `keykus://localhost/skin/<hash>`, `/shot/<profile>/<file>`.
fn read_media(app: &AppHandle, path: &str) -> Option<(Vec<u8>, &'static str)> {
    let decoded = urlencoding::decode(path).ok()?;
    let state = app.state::<App>();
    if decoded == "/mcfont.ttf" {
        return Some((gameart::font(&state.paths)?, "font/ttf"));
    }
    if decoded == "/steve" {
        return Some((gameart::steve(&state.paths)?, "image/png"));
    }
    let mut parts = decoded.trim_start_matches('/').split('/');
    let file = match (parts.next()?, parts.next()?, parts.next()) {
        ("hw", id, None) => return hardware::stored(&state.paths, id),
        ("icon", name, None) => return extras::profile_icon(&state.paths, name),
        ("wallpaper", _, None) => {
            let bytes = std::fs::read(state.paths.meta().join("wallpaper")).ok()?;
            let kind = extras::image_kind(&bytes)?;
            return Some((bytes, kind));
        }
        ("panorama", version, Some(face)) if is_plain_name(version) => {
            return Some((gameart::panorama(&state.paths, version, face.parse().ok()?)?, "image/png"));
        }
        ("skin", hash, None) => skins::texture_path(&state.paths, hash)?,
        ("shot", profile, Some(name)) if is_plain_name(name) => {
            state.read(|d| d.profiles.iter().any(|p| p.id == profile)).then_some(())?;
            state.paths.screenshots(profile).join(name)
        }
        _ => return None,
    };
    let kind = if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")) { "image/jpeg" } else { "image/png" };
    Some((std::fs::read(file).ok()?, kind))
}

fn window_color(theme: &str) -> tauri::window::Color {
    match theme {
        "kar" => tauri::window::Color(236, 235, 230, 255),
        "orman" => tauri::window::Color(10, 17, 13, 255),
        "okyanus" => tauri::window::Color(10, 16, 25, 255),
        "gul" => tauri::window::Color(20, 11, 10, 255),
        "kehribar" => tauri::window::Color(20, 16, 10, 255),
        _ => tauri::window::Color(13, 14, 17, 255),
    }
}

/// The skin window shows other people's websites; they get no access to the backend.
fn main_window_only<R, F>(commands: F) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static
where
    R: tauri::Runtime,
    F: Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
{
    move |invoke| {
        if invoke.message.webview().label() != "main" {
            invoke.resolver.reject("not allowed");
            return true;
        }
        commands(invoke)
    }
}

pub fn run() {
    if tauri::webview_version().is_err() {
        fatal("Keykus Launcher için Microsoft Edge WebView2 gerekiyor. Bu bilgisayarda yüklü değil.

https://developer.microsoft.com/microsoft-edge/webview2/ adresinden \"Evergreen Bootstrapper\" ile ücretsiz kurabilirsin.".to_string());
    }
    let paths = Paths::portable().unwrap_or_else(|e| fatal(format!("{e:#}")));

    let total_memory_mb = {
        let mut sys = sysinfo::System::new();
        sys.refresh_memory();
        (sys.total_memory() / 1024 / 1024) as u32
    };
    let first_run = !paths.store().exists();
    let mut data = Data::load(&paths.store());
    if first_run {
        data.settings.memory_mb = store::recommended_memory(total_memory_mb as u64);
    }
    let net = Net::configured(&data.settings.proxy, data.settings.max_downloads).unwrap_or_else(|e| fatal(format!("{e:#}")));
    let webview_dir = paths.webview();
    let color = window_color(&data.settings.theme);
    let saved_window = data.settings.window.clone();
    let zoom = data.settings.appearance["zoom"].as_f64().unwrap_or(100.0) / 100.0;
    let args: Vec<String> = std::env::args().collect();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if let Some(profile) = play_argument(&argv) {
                let _ = app.emit("cli-play", profile);
            }
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .register_asynchronous_uri_scheme_protocol("keykus", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_string();
            std::thread::spawn(move || {
                let response = match read_media(&app, &path) {
                    Some((bytes, kind)) => tauri::http::Response::builder()
                        .status(200)
                        .header("content-type", kind)
                        .header("access-control-allow-origin", "*")
                        .body(bytes),
                    None => tauri::http::Response::builder().status(404).body(Vec::new()),
                };
                responder.respond(response.expect("static response headers are valid"));
            });
        })
        .manage(App {
            paths,
            net,
            data: Mutex::new(data),
            running: Mutex::new(HashMap::new()),
            quit_when_idle: AtomicBool::new(false),
            pending_play: Mutex::new(play_argument(&args)),
            total_memory_mb,
            ms_login: Mutex::new(None),
            hosts: hostcmd::Hosts::default(),
        })
        .invoke_handler(main_window_only(tauri::generate_handler![
            commands::get_state, commands::list_versions,
            bedrock::bedrock_info, bedrock::bedrock_worlds, bedrock::bedrock_play, bedrock::bedrock_open, bedrock::bedrock_import, commands::loader_versions,
            commands::save_profile, commands::delete_profile, commands::duplicate_profile,
            commands::select_profile, commands::open_folder, commands::profile_stats,
            commands::copy_game_options, commands::create_shortcut,
            commands::add_account, commands::select_account, commands::remove_account,
            commands::skin_library, commands::skin_pick, commands::skin_add_file, commands::skin_from_input,
            commands::skin_browse, commands::skin_apply, commands::skin_clear, commands::skin_remove,
            commands::save_settings, commands::pick_java,
            commands::mods_list, commands::mods_count, commands::mods_toggle, commands::mods_remove,
            commands::mods_add, commands::mods_pick, commands::mods_can_undo, commands::mods_undo,
            commands::mods_boost, commands::mods_identify, commands::precheck, commands::apply_fix,
            commands::catalog_search, commands::catalog_detail, commands::catalog_versions,
            commands::catalog_check, commands::catalog_install, commands::catalog_updates,
            commands::pack_install, commands::pack_import, commands::pack_pick, commands::pack_export,
            commands::pack_check_update,
            commands::import_scan, commands::import_run,
            commands::worlds_list, commands::worlds_open, commands::worlds_delete,
            commands::worlds_backup, commands::worlds_backups, commands::worlds_restore, commands::worlds_backup_delete,
            commands::servers_list, commands::servers_add, commands::servers_remove, commands::server_ping,
            commands::screenshots_list, commands::screenshots_delete,
            commands::history_list, commands::crash_reports, commands::crash_read, commands::log_share,
            commands::open_url,
            commands::news_list, commands::news_read, commands::config_list, commands::config_read, commands::config_write,
            commands::storage_info, commands::storage_clean, commands::profile_pin, commands::mods_set_all, commands::open_content_folder,
            commands::worlds_import, commands::worlds_copy, commands::worlds_export,
            commands::datapacks_list, commands::datapacks_pick, commands::datapacks_remove,
            commands::ms_login_start, commands::ms_login_cancel, commands::service_add, commands::system_info, commands::hardware_photo, commands::hardware_pick, commands::hardware_clear, commands::hardware_find, commands::hardware_retry, commands::steve_ensure, commands::wallpaper_pick, commands::win_set_zoom, commands::profile_notes, commands::java_find, commands::app_version, commands::open_screenshots,
            commands::options_read, commands::options_write, commands::packs_active, commands::pack_set_active,
            commands::catalog_changelog, commands::profile_icon_pick, commands::save_text,
            commands::servers_update, commands::servers_move, commands::worlds_rename,
            commands::screenshot_wallpaper, commands::screenshot_reveal,
            hostcmd::host_start, hostcmd::host_stop, hostcmd::host_restart, hostcmd::host_kill, hostcmd::host_install,
            hostcmd::host_eula, hostcmd::host_command, hostcmd::host_log, hostcmd::host_quit_all, hostcmd::host_usage,
            hostcmd::host_versions, hostcmd::host_loader_versions, hostcmd::host_create, hostcmd::host_save, hostcmd::host_delete, hostcmd::host_upgrade,
            hostcmd::host_properties, hostcmd::host_properties_write, hostcmd::host_people, hostcmd::host_person, hostcmd::host_kick,
            hostcmd::host_world, hostcmd::host_world_backup, hostcmd::host_world_restore, hostcmd::host_world_reset,
            hostcmd::host_world_import, hostcmd::host_world_to_profile, hostcmd::host_backup_delete,
            hostcmd::host_content, hostcmd::host_content_toggle, hostcmd::host_content_remove, hostcmd::host_content_add,
            hostcmd::host_content_search, hostcmd::host_content_install, hostcmd::host_addresses, hostcmd::host_add_to_profile, hostcmd::host_open,
            commands::play, commands::stop, commands::win_minimize, commands::win_close, commands::win_toggle_maximize,
        ]))
        .on_window_event(|window, event| {
            // Alt+F4 and the taskbar's close go through the same checks as the close button.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    if let Some(webview) = window.app_handle().get_webview_window("main") {
                        commands::close_main(window.app_handle(), &webview);
                    }
                }
            }
        })
        .setup(move |app| {
            let (width, height) = saved_window.as_ref().map_or((980.0, 620.0), |w| (w.width.max(840) as f64, w.height.max(540) as f64));
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Keykus Launcher")
                .inner_size(width, height)
                .min_inner_size(840.0, 540.0)
                .maximized(saved_window.as_ref().is_some_and(|w| w.maximized))
                .visible(false)
                .decorations(false)
                .center()
                .background_color(color)
                // Remote mod descriptions contain links; the launcher window must never follow them.
                .on_navigation(|url| url.host_str() == Some("tauri.localhost"))
                // Keeps WebView2's profile out of AppData, otherwise the app isn't portable.
                .data_directory(webview_dir.clone())
                .build()?;
            // A saved position may be on a monitor that's no longer connected.
            let on_screen = saved_window.as_ref().filter(|w| {
                window.available_monitors().unwrap_or_default().iter().any(|m| {
                    let (p, s) = (m.position(), m.size());
                    (p.x..p.x + s.width as i32).contains(&(w.x + 80)) && (p.y..p.y + s.height as i32).contains(&(w.y + 16))
                })
            });
            if let Some(w) = on_screen {
                window.set_position(tauri::PhysicalPosition::new(w.x, w.y))?;
            }
            if zoom != 1.0 {
                window.set_zoom(zoom.clamp(0.75, 1.5))?;
            }
            window.show()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| fatal(format!("{e:#}")));
}
