//! Hosted servers while the launcher runs: installing, starting and stopping them,
//! their consoles, players, worlds and mods, and what the page asks about them.

use crate::catalog::{self, Ctx, Host, InstallResult, SearchResult};
use crate::extras;
use crate::game;
use crate::hosting::{self, Address, HostBackup, List, LogEvent, Person};
use crate::mods::{self, LocalMod};
use crate::net::{Progress, Report};
use crate::servers;
use crate::store::{self, Hosted, Kind, Loader, Profile, ServerKind, Source};
use crate::worlds::{self, World};
use crate::{err, App, R};
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot};

const LOG_LINES: usize = 2000;
/// How long a server gets to save and close after `stop` before it's ended by force.
const STOP_GRACE: Duration = Duration::from_secs(60);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Crashes within this window that still get an automatic restart.
const RESTART_WINDOW: Duration = Duration::from_secs(600);
const RESTARTS_ALLOWED: usize = 3;

fn text_err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

#[derive(Default)]
pub struct Hosts {
    live: Mutex<HashMap<String, Live>>,
    consoles: Mutex<HashMap<String, Console>>,
    /// How each server last ended, so a page opened later can still say it crashed.
    ended: Mutex<HashMap<String, Ended>>,
    crashes: Mutex<HashMap<String, Vec<Instant>>>,
    quitting: AtomicBool,
    runs: AtomicU64,
    usage: Mutex<Option<sysinfo::System>>,
}

#[derive(Default)]
struct Console {
    lines: VecDeque<String>,
    total: u64,
}

/// A server that is installing, starting, running or stopping.
struct Live {
    run: u64,
    state: &'static str,
    stage: String,
    done: u64,
    total: u64,
    players: BTreeSet<String>,
    since: u64,
    input: Option<mpsc::UnboundedSender<String>>,
    kill: Option<oneshot::Sender<()>>,
    stop_requested: bool,
    restart: bool,
    pid: Option<u32>,
    message: Option<String>,
}

#[derive(Clone)]
struct Ended {
    state: &'static str,
    message: Option<String>,
    code: Option<i32>,
}

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct HostStatus {
    pub id: String,
    /// installing, starting, running, stopping; or how it ended: stopped, crashed, failed.
    pub state: String,
    pub stage: String,
    pub done: u64,
    pub total: u64,
    pub players: Vec<String>,
    pub since: u64,
    pub message: Option<String>,
    pub code: Option<i32>,
}

fn status_of(id: &str, l: &Live) -> HostStatus {
    HostStatus {
        id: id.to_string(),
        state: l.state.to_string(),
        stage: l.stage.clone(),
        done: l.done,
        total: l.total,
        players: l.players.iter().cloned().collect(),
        since: l.since,
        message: l.message.clone(),
        code: None,
    }
}

fn ended_status(id: &str, e: &Ended) -> HostStatus {
    HostStatus { id: id.to_string(), state: e.state.to_string(), message: e.message.clone(), code: e.code, ..Default::default() }
}

impl Hosts {
    pub fn any_live(&self) -> bool {
        !self.live.lock().unwrap().is_empty()
    }

    pub fn statuses(&self) -> Vec<HostStatus> {
        let live = self.live.lock().unwrap();
        let mut out: Vec<HostStatus> = live.iter().map(|(id, l)| status_of(id, l)).collect();
        for (id, e) in self.ended.lock().unwrap().iter() {
            if !live.contains_key(id) {
                out.push(ended_status(id, e));
            }
        }
        out
    }
}

fn emit(app: &AppHandle, status: HostStatus) {
    let _ = app.emit("host-state", status);
}

fn emit_id(app: &AppHandle, id: &str) {
    let state = app.state::<App>();
    let status = state.hosts.live.lock().unwrap().get(id).map(|l| status_of(id, l));
    if let Some(status) = status {
        emit(app, status);
    }
}

fn log(app: &AppHandle, id: &str, line: String) {
    let state = app.state::<App>();
    {
        let mut consoles = state.hosts.consoles.lock().unwrap();
        let console = consoles.entry(id.to_string()).or_default();
        if console.lines.len() >= LOG_LINES {
            console.lines.pop_front();
        }
        console.lines.push_back(line.clone());
        console.total += 1;
    }
    let _ = app.emit("host-log", (id, line));
}

fn clear_console(state: &App, id: &str) {
    state.hosts.consoles.lock().unwrap().remove(id);
}

fn console_total(state: &App, id: &str) -> u64 {
    state.hosts.consoles.lock().unwrap().get(id).map_or(0, |c| c.total)
}

/// Lines printed after the console had `mark` lines in total.
fn console_since(state: &App, id: &str, mark: u64) -> Vec<String> {
    let consoles = state.hosts.consoles.lock().unwrap();
    let Some(c) = consoles.get(id) else { return Vec::new() };
    let new = c.total.saturating_sub(mark) as usize;
    c.lines.iter().rev().take(new).cloned().collect()
}

fn hosted(state: &App, id: &str) -> R<Hosted> {
    state.read(|d| d.hosted.iter().find(|h| h.id == id).cloned()).ok_or_else(|| "Sunucu bulunamadı".to_string())
}

fn update_hosted(state: &App, id: &str, f: impl FnOnce(&mut Hosted)) -> R<()> {
    state.write(|d| {
        if let Some(h) = d.hosted.iter_mut().find(|h| h.id == id) {
            f(h);
        }
    })
}

fn is_live(state: &App, id: &str) -> bool {
    state.hosts.live.lock().unwrap().contains_key(id)
}

fn require_stopped(state: &App, id: &str) -> R<()> {
    if is_live(state, id) {
        return Err("Önce sunucuyu durdur".into());
    }
    Ok(())
}

/// The console of a server that is up and taking commands.
fn running_input(state: &App, id: &str) -> Option<mpsc::UnboundedSender<String>> {
    state.hosts.live.lock().unwrap().get(id).filter(|l| l.state == "running").and_then(|l| l.input.clone())
}

fn claim(state: &App, id: &str, first: &'static str) -> R<(u64, oneshot::Receiver<()>)> {
    let (tx, rx) = oneshot::channel();
    let run = state.hosts.runs.fetch_add(1, Ordering::Relaxed) + 1;
    {
        let mut live = state.hosts.live.lock().unwrap();
        if live.contains_key(id) {
            return Err("Bu sunucu şu an meşgul".into());
        }
        live.insert(id.to_string(), Live {
            run,
            state: first,
            stage: String::new(),
            done: 0,
            total: 0,
            players: BTreeSet::new(),
            since: store::now_secs(),
            input: None,
            kill: Some(tx),
            stop_requested: false,
            restart: false,
            pid: None,
            message: None,
        });
    }
    state.hosts.ended.lock().unwrap().remove(id);
    Ok((run, rx))
}

/// Takes a server off the live list and records how it ended.
fn finish(app: &AppHandle, id: &str, run: u64, how: &'static str, message: Option<String>, code: Option<i32>) {
    let state = app.state::<App>();
    {
        let mut live = state.hosts.live.lock().unwrap();
        if live.get(id).is_some_and(|l| l.run == run) {
            live.remove(id);
        }
    }
    let ended = Ended { state: how, message, code };
    state.hosts.ended.lock().unwrap().insert(id.to_string(), ended.clone());
    emit(app, ended_status(id, &ended));
}

/// Something went wrong before a run could even begin.
fn fail(app: &AppHandle, id: &str, message: String) {
    log(app, id, format!("[Keykus] {message}"));
    let state = app.state::<App>();
    let ended = Ended { state: "failed", message: Some(message), code: None };
    state.hosts.ended.lock().unwrap().insert(id.to_string(), ended.clone());
    emit(app, ended_status(id, &ended));
}

fn reporter(app: &AppHandle, id: &str, run: u64) -> Report {
    let (app, id) = (app.clone(), id.to_string());
    Arc::new(move |p: Progress| {
        let state = app.state::<App>();
        let status = {
            let mut live = state.hosts.live.lock().unwrap();
            let Some(l) = live.get_mut(&id).filter(|l| l.run == run) else { return };
            l.stage = p.stage;
            l.done = p.done;
            l.total = p.total;
            status_of(&id, l)
        };
        emit(&app, status);
    })
}

fn set_stage(app: &AppHandle, id: &str, run: u64, stage: &str) {
    reporter(app, id, run)(Progress { stage: stage.to_string(), done: 0, total: 0, speed: 0 });
}

/// Resolves when asked to stop; a sender that went away without asking never resolves.
async fn asked(rx: &mut oneshot::Receiver<()>) {
    if rx.await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// With the player's quit pending, leaves once no server is busy any more.
fn maybe_quit(app: &AppHandle) {
    let state = app.state::<App>();
    if !state.hosts.quitting.load(Ordering::Relaxed) || state.hosts.any_live() {
        return;
    }
    if state.running.lock().unwrap().is_empty() {
        app.exit(0);
    } else {
        state.quit_when_idle.store(true, Ordering::Relaxed);
    }
}

// ---- Install ---------------------------------------------------------------

fn begin_install(app: &AppHandle, id: &str, then_start: bool) -> R<()> {
    let state = app.state::<App>();
    let server = hosted(&state, id)?;
    let (run, mut cancel) = claim(&state, id, "installing")?;
    clear_console(&state, id);
    // The state goes out first: the page starts a fresh console when it sees a run begin.
    emit_id(app, id);
    log(app, id, format!("[Keykus] {} {} kuruluyor", hosting::label(server.kind), server.version));
    let (app, id) = (app.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
        let state = app.state::<App>();
        let dir = state.paths.hosted(&id);
        let report = reporter(&app, &id, run);
        let sink = {
            let (app, id) = (app.clone(), id.clone());
            move |line: String| log(&app, &id, line)
        };
        let result = tokio::select! {
            r = hosting::install(&state.net, &state.paths, &server, &dir, &report, &sink) => Some(r),
            _ = asked(&mut cancel) => None,
        };
        match result {
            Some(Ok(done)) => {
                let _ = update_hosted(&state, &id, |h| {
                    h.installed = true;
                    h.start_jar = done.start_jar;
                    h.start_args = done.start_args;
                    if done.loader_version.is_some() {
                        h.loader_version = done.loader_version;
                    }
                });
                log(&app, &id, "[Keykus] Kurulum tamamlandı".into());
                finish(&app, &id, run, "stopped", None, None);
                if then_start {
                    if let Err(e) = start(&app, &id) {
                        fail(&app, &id, e);
                    }
                }
            }
            Some(Err(e)) => {
                let message = err(e);
                log(&app, &id, format!("[Keykus] Kurulum başarısız: {message}"));
                finish(&app, &id, run, "failed", Some(message), None);
            }
            None => {
                log(&app, &id, "[Keykus] Kurulum iptal edildi".into());
                finish(&app, &id, run, "stopped", None, None);
            }
        }
        maybe_quit(&app);
    });
    Ok(())
}

// ---- Run -------------------------------------------------------------------

fn apply(app: &AppHandle, id: &str, run: u64, event: LogEvent) {
    let state = app.state::<App>();
    let status = {
        let mut live = state.hosts.live.lock().unwrap();
        let Some(l) = live.get_mut(id).filter(|l| l.run == run) else { return };
        match event {
            LogEvent::Ready => {
                l.state = "running";
                l.stage.clear();
                l.message = None;
            }
            LogEvent::Stopping => l.state = "stopping",
            LogEvent::Joined(name) => {
                l.players.insert(name);
            }
            LogEvent::Left(name) => {
                l.players.remove(&name);
            }
            LogEvent::Online(names) => l.players = names.into_iter().collect(),
            LogEvent::PortTaken => l.message = Some("Port kullanımda: aynı portta başka bir sunucu açık olabilir. Ayarlar'dan portu değiştir.".into()),
            LogEvent::NeedsEula => l.message = Some("Minecraft EULA'sı kabul edilmemiş".into()),
        }
        status_of(id, l)
    };
    emit(app, status);
}

fn line_sink(app: &AppHandle, id: &str, run: u64) -> impl Fn(String) + Send + Sync + 'static {
    let (app, id) = (app.clone(), id.to_string());
    move |line: String| {
        let event = hosting::log_event(&line);
        log(&app, &id, line);
        if let Some(event) = event {
            apply(&app, &id, run, event);
        }
    }
}

/// Runs the server until it exits or is ended by force; returns its exit code.
async fn run_process(app: &AppHandle, id: &str, run: u64, java: &Path, args: &[String], dir: &Path, kill: &mut oneshot::Receiver<()>) -> anyhow::Result<i32> {
    if !java.exists() {
        anyhow::bail!("Java bulunamadı: {}", java.display());
    }
    let mut child = tokio::process::Command::new(java)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .context("sunucu başlatılamadı")?;
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    {
        let state = app.state::<App>();
        let mut live = state.hosts.live.lock().unwrap();
        if let Some(l) = live.get_mut(id).filter(|l| l.run == run) {
            l.input = Some(tx);
            l.pid = child.id();
        }
    }
    let mut stdin = child.stdin.take();
    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            let Some(pipe) = stdin.as_mut() else { break };
            let mut bytes = line.into_bytes();
            bytes.push(b'\n');
            if pipe.write_all(&bytes).await.is_err() || pipe.flush().await.is_err() {
                break;
            }
        }
    });
    let stdout = child.stdout.take().context("stdout yok")?;
    let stderr = child.stderr.take().context("stderr yok")?;
    tokio::spawn(game::pump(stdout, line_sink(app, id, run)));
    tokio::spawn(game::pump(stderr, line_sink(app, id, run)));
    tokio::select! {
        status = child.wait() => Ok(status?.code().unwrap_or(-1)),
        _ = asked(kill) => {
            let _ = child.kill().await;
            Ok(-1)
        }
    }
}

fn recent_crashes(state: &App, id: &str) -> usize {
    let mut crashes = state.hosts.crashes.lock().unwrap();
    let list = crashes.entry(id.to_string()).or_default();
    list.retain(|t| t.elapsed() < RESTART_WINDOW);
    list.push(Instant::now());
    list.len()
}

fn start(app: &AppHandle, id: &str) -> R<()> {
    let state = app.state::<App>();
    let server = hosted(&state, id)?;
    let dir = state.paths.hosted(id);
    if !hosting::eula_accepted(&dir) {
        return Err("eula".into());
    }
    let port = hosting::port_of(&dir);
    if !is_live(&state, id) && hosting::port_busy(port) {
        return Err(format!("{port} portunu başka bir program kullanıyor. Sunucunun Ayarlar sekmesinden portu değiştirip tekrar dene."));
    }
    let (run, mut kill) = claim(&state, id, "starting")?;
    clear_console(&state, id);
    let _ = update_hosted(&state, id, |h| h.last_started = store::now_secs());
    emit_id(app, id);
    log(app, id, format!("[Keykus] {} başlatılıyor ({} {})", server.name, hosting::label(server.kind), server.version));
    let (app, id) = (app.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
        let state = app.state::<App>();
        let report = reporter(&app, &id, run);
        let java = tokio::select! {
            j = hosting::java_for(&state.net, &state.paths, &server, &report) => j,
            _ = asked(&mut kill) => {
                log(&app, &id, "[Keykus] Başlatma iptal edildi".into());
                finish(&app, &id, run, "stopped", None, None);
                maybe_quit(&app);
                return;
            }
        };
        let started = Instant::now();
        let result = match java {
            Ok(java) => {
                set_stage(&app, &id, run, "Sunucu açılıyor");
                let args = hosting::command(&server, &dir);
                run_process(&app, &id, run, &java, &args, &dir, &mut kill).await
            }
            Err(e) => Err(e),
        };
        let seconds = started.elapsed().as_secs();
        if seconds > 0 {
            let _ = update_hosted(&state, &id, |h| h.run_seconds += seconds);
        }
        let (stop_asked, restart, message) = state
            .hosts
            .live
            .lock()
            .unwrap()
            .get(&id)
            .filter(|l| l.run == run)
            .map_or((false, false, None), |l| (l.stop_requested, l.restart, l.message.clone()));
        let (how, message, code) = match result {
            Ok(code) if stop_asked || code == 0 => ("stopped", None, Some(code)),
            Ok(code) => ("crashed", Some(message.unwrap_or_else(|| format!("Sunucu beklenmedik şekilde kapandı (çıkış kodu {code})"))), Some(code)),
            Err(e) => ("failed", Some(err(e)), None),
        };
        log(&app, &id, match how {
            "stopped" => "[Keykus] Sunucu kapandı".to_string(),
            "crashed" => format!("[Keykus] Sunucu çöktü: {}", message.clone().unwrap_or_default()),
            _ => format!("[Keykus] Sunucu başlatılamadı: {}", message.clone().unwrap_or_default()),
        });
        finish(&app, &id, run, how, message, code);

        let quitting = state.hosts.quitting.load(Ordering::Relaxed);
        if restart && !quitting {
            if let Err(e) = start(&app, &id) {
                fail(&app, &id, e);
            }
        } else if how == "crashed" && !quitting && hosted(&state, &id).is_ok_and(|h| h.auto_restart) {
            if recent_crashes(&state, &id) <= RESTARTS_ALLOWED {
                log(&app, &id, "[Keykus] 10 saniye sonra yeniden başlatılıyor".into());
                tokio::time::sleep(Duration::from_secs(10)).await;
                let still_wanted = !state.hosts.quitting.load(Ordering::Relaxed) && !is_live(&state, &id) && hosted(&state, &id).is_ok_and(|h| h.auto_restart);
                if still_wanted {
                    if let Err(e) = start(&app, &id) {
                        fail(&app, &id, e);
                    }
                }
            } else {
                log(&app, &id, "[Keykus] 10 dakikada üç kez çöktü, otomatik yeniden başlatma durduruldu".into());
            }
        }
        maybe_quit(&app);
    });
    Ok(())
}

/// Asks a server to save and close; it's ended by force if it hasn't after the grace period.
fn stop_one(app: &AppHandle, id: &str, restart: bool) {
    let state = app.state::<App>();
    let (status, run) = {
        let mut live = state.hosts.live.lock().unwrap();
        let Some(l) = live.get_mut(id) else { return };
        if l.state == "installing" {
            if let Some(k) = l.kill.take() {
                let _ = k.send(());
            }
            return;
        }
        l.restart = restart;
        if l.stop_requested {
            return;
        }
        l.stop_requested = true;
        match &l.input {
            Some(tx) => {
                let _ = tx.send("stop".to_string());
                l.state = "stopping";
            }
            // Still fetching Java: nothing to save yet.
            None => {
                if let Some(k) = l.kill.take() {
                    let _ = k.send(());
                }
            }
        }
        (status_of(id, l), l.run)
    };
    emit(app, status);
    let (app, id) = (app.clone(), id.to_string());
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(STOP_GRACE).await;
        let state = app.state::<App>();
        let forced = state
            .hosts
            .live
            .lock()
            .unwrap()
            .get_mut(&id)
            .filter(|l| l.run == run)
            .and_then(|l| l.kill.take())
            .is_some_and(|k| k.send(()).is_ok());
        if forced {
            log(&app, &id, "[Keykus] Sunucu 60 saniyede kapanmadı, zorla kapatıldı".into());
        }
    });
}

// ---- Commands: lifecycle ---------------------------------------------------

#[tauri::command]
pub fn host_start(app: AppHandle, state: State<'_, App>, id: String) -> R<()> {
    let server = hosted(&state, &id)?;
    if !hosting::eula_accepted(&state.paths.hosted(&id)) {
        return Err("eula".into());
    }
    if !server.installed {
        return begin_install(&app, &id, true);
    }
    start(&app, &id)
}

#[tauri::command]
pub fn host_stop(app: AppHandle, id: String) {
    stop_one(&app, &id, false);
}

#[tauri::command]
pub fn host_restart(app: AppHandle, state: State<'_, App>, id: String) -> R<()> {
    let up = state.hosts.live.lock().unwrap().get(&id).is_some_and(|l| l.state != "installing");
    if up {
        stop_one(&app, &id, true);
        Ok(())
    } else {
        host_start(app, state, id)
    }
}

#[tauri::command]
pub fn host_kill(app: AppHandle, state: State<'_, App>, id: String) {
    let sender = state.hosts.live.lock().unwrap().get_mut(&id).and_then(|l| {
        l.stop_requested = true;
        l.restart = false;
        l.kill.take()
    });
    if let Some(k) = sender {
        let _ = k.send(());
        log(&app, &id, "[Keykus] Zorla kapatıldı".into());
    }
}

#[tauri::command]
pub fn host_install(app: AppHandle, state: State<'_, App>, id: String) -> R<()> {
    require_stopped(&state, &id)?;
    begin_install(&app, &id, false)
}

/// Only from the player's click on the EULA box.
#[tauri::command]
pub fn host_eula(state: State<'_, App>, id: String) -> R<()> {
    hosted(&state, &id)?;
    hosting::accept_eula(&state.paths.hosted(&id)).map_err(err)
}

#[tauri::command]
pub fn host_command(app: AppHandle, state: State<'_, App>, id: String, line: String) -> R<()> {
    let line = line.trim().trim_start_matches('/').trim().to_string();
    if line.is_empty() {
        return Ok(());
    }
    if line.chars().count() > 1000 || line.contains(['\n', '\r']) {
        return Err("Komut tek satır olmalı".into());
    }
    let tx = {
        let mut live = state.hosts.live.lock().unwrap();
        let l = live.get_mut(&id).filter(|l| matches!(l.state, "running" | "starting"));
        let l = l.ok_or("Sunucu açık değil")?;
        if line == "stop" {
            l.stop_requested = true;
        }
        l.input.clone().ok_or("Sunucu henüz komut almıyor")?
    };
    log(&app, &id, format!("> {line}"));
    tx.send(line).map_err(|_| "Sunucu komut almıyor".to_string())
}

#[tauri::command]
pub fn host_log(state: State<'_, App>, id: String) -> Vec<String> {
    state.hosts.consoles.lock().unwrap().get(&id).map(|c| c.lines.iter().cloned().collect()).unwrap_or_default()
}

/// Stops every server, then quits once they have closed.
#[tauri::command]
pub fn host_quit_all(app: AppHandle, state: State<'_, App>) {
    state.hosts.quitting.store(true, Ordering::Relaxed);
    let ids: Vec<String> = state.hosts.live.lock().unwrap().keys().cloned().collect();
    for id in &ids {
        stop_one(&app, id, false);
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    maybe_quit(&app);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    memory_mb: u64,
    cpu: f32,
}

/// Memory and processor use of a running server, for the page to poll.
#[tauri::command]
pub fn host_usage(state: State<'_, App>, id: String) -> Option<Usage> {
    let pid = state.hosts.live.lock().unwrap().get(&id).and_then(|l| l.pid)?;
    let mut guard = state.hosts.usage.lock().unwrap();
    let sys = guard.get_or_insert_with(sysinfo::System::new);
    let pid = sysinfo::Pid::from_u32(pid);
    sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    let process = sys.process(pid)?;
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
    Some(Usage { memory_mb: process.memory() / 1024 / 1024, cpu: process.cpu_usage() / cores })
}

// ---- Commands: creating and changing servers --------------------------------

#[tauri::command]
pub async fn host_versions(state: State<'_, App>, kind: ServerKind) -> R<Vec<String>> {
    hosting::versions(&state.net, kind).await.map_err(err)
}

#[tauri::command]
pub async fn host_loader_versions(state: State<'_, App>, kind: ServerKind, game: String) -> R<Vec<String>> {
    hosting::loader_versions(&state.net, kind, &game).await.map_err(err)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewHost {
    name: String,
    version: String,
    kind: ServerKind,
    #[serde(default)]
    loader_version: Option<String>,
    memory_mb: u32,
    /// The player ticked the EULA box.
    eula: bool,
    /// server.properties values to begin with.
    #[serde(default)]
    properties: BTreeMap<String, String>,
    #[serde(default)]
    from_profile: Option<String>,
    #[serde(default)]
    copy_mods: bool,
    /// A world of that profile to become the server's world.
    #[serde(default)]
    world: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Created {
    server: Hosted,
    copied: usize,
    skipped: Vec<String>,
}

fn other_ports(state: &App, except: &str) -> Vec<u16> {
    let ids: Vec<String> = state.read(|d| d.hosted.iter().filter(|h| h.id != except).map(|h| h.id.clone()).collect());
    ids.iter().map(|id| hosting::port_of(&state.paths.hosted(id))).collect()
}

/// Copies a profile's mods that can run on a server, with their configs.
/// Returns how many were copied and the names of the client-only ones left behind.
async fn copy_profile_mods(state: &App, profile: &Profile, dir: &Path, kind: ServerKind) -> anyhow::Result<(usize, Vec<String>)> {
    let from = state.paths.mods(&profile.id);
    let to = hosting::content_dir(dir, kind).context("bu sunucu türü mod almaz")?;
    let index = mods::read_index(&from);
    let ids: Vec<String> = index.values().filter(|e| e.source == Source::Modrinth).map(|e| e.project.clone()).collect();
    let sides = hosting::server_sides(&state.net, &ids).await;
    let unsupported: HashSet<String> = index
        .values()
        .filter(|e| e.source == Source::Modrinth && sides.get(&e.project).is_some_and(|s| s == "unsupported"))
        .map(|e| e.file.clone())
        .collect();
    let instance = state.paths.instance(&profile.id);
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&to)?;
        let (mut copied, mut skipped) = (0, Vec::new());
        for m in mods::list(&from, Kind::Mod).into_iter().filter(|m| m.enabled) {
            let path = from.join(&m.file);
            if unsupported.contains(&m.file) || hosting::client_only(&path) {
                skipped.push(m.name);
                continue;
            }
            std::fs::copy(&path, to.join(&m.file))?;
            copied += 1;
        }
        let kept: mods::Index = index.into_iter().filter(|(_, e)| to.join(&e.file).exists()).collect();
        mods::write_index(&to, &kept)?;
        // Mods read their settings from here; a server with other values can refuse players.
        for folder in ["config", "defaultconfigs"] {
            let source = instance.join(folder);
            if source.is_dir() {
                worlds::copy_tree(&source, &dir.join(folder))?;
            }
        }
        anyhow::Ok((copied, skipped))
    })
    .await?
}

fn plain_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 40 && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-_ ".contains(c))
}

#[tauri::command]
pub async fn host_create(app: AppHandle, state: State<'_, App>, draft: NewHost) -> R<Created> {
    if !draft.eula {
        return Err("Sunucu kurmak için Minecraft EULA'sını kabul etmelisin".into());
    }
    let version = draft.version.trim().to_string();
    if !plain_version(&version) {
        return Err("Geçersiz sürüm".into());
    }
    let name: String = match draft.name.trim() {
        "" => format!("{} {version}", hosting::label(draft.kind)),
        n => n.chars().take(40).collect(),
    };
    let mut props = BTreeMap::new();
    for (key, value) in &draft.properties {
        props.insert(key.clone(), hosting::check_property(key, value, &version).map_err(err)?);
    }
    let taken = other_ports(&state, "");
    match props.get("server-port").and_then(|p| p.parse::<u16>().ok()) {
        Some(port) if taken.contains(&port) => return Err(format!("{port} portunu başka bir sunucun kullanıyor")),
        Some(_) => {}
        None => {
            props.insert("server-port".into(), hosting::free_port(&taken).to_string());
        }
    }
    props.entry("motd".into()).or_insert_with(|| name.clone());

    let id = store::new_id();
    let dir = state.paths.hosted(&id);
    std::fs::create_dir_all(&dir).map_err(text_err)?;
    let setup = async {
        hosting::write_properties(&dir, &props)?;
        hosting::accept_eula(&dir)?;
        let (mut copied, mut skipped) = (0, Vec::new());
        if let Some(pid) = &draft.from_profile {
            let profile = state.profile(pid).map_err(anyhow::Error::msg)?;
            if draft.copy_mods && hosting::loader(draft.kind) == Some(profile.loader) && profile.loader != Loader::Vanilla {
                (copied, skipped) = copy_profile_mods(&state, &profile, &dir, draft.kind).await?;
            }
            if let Some(folder) = draft.world.as_deref().filter(|f| !f.is_empty()) {
                hosting::import_world(&dir, draft.kind, &state.paths.saves(pid), folder)?;
            }
        }
        anyhow::Ok((copied, skipped))
    };
    let (copied, skipped) = match setup.await {
        Ok(done) => done,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(err(e));
        }
    };
    let ceiling = state.total_memory_mb.max(2048);
    let server = Hosted {
        id: id.clone(),
        name,
        version,
        kind: draft.kind,
        loader_version: draft.loader_version.filter(|v| !v.trim().is_empty()),
        memory_mb: draft.memory_mb.clamp(1024, ceiling),
        icon: "server".into(),
        created: store::now_secs(),
        profile_id: draft.from_profile.unwrap_or_default(),
        ..Default::default()
    };
    state.write(|d| d.hosted.push(server.clone()))?;
    begin_install(&app, &id, false)?;
    Ok(Created { server, copied, skipped })
}

/// Moves a stopped server to a later game version. Worlds only upgrade, so the world is backed up
/// first and an older version is refused.
#[tauri::command]
pub async fn host_upgrade(app: AppHandle, state: State<'_, App>, id: String, version: String) -> R<()> {
    let server = hosted(&state, &id)?;
    require_stopped(&state, &id)?;
    let version = version.trim().to_string();
    if !plain_version(&version) {
        return Err("Geçersiz sürüm".into());
    }
    if !hosting::newer(&version, &server.version) {
        return Err("Sadece daha yeni bir sürüme geçilebilir: dünya eski sürümde açılmaz".into());
    }
    // Checked before anything changes, so a server is never left on a version it can't install.
    let name = hosting::label(server.kind);
    let available = match server.kind {
        ServerKind::Paper | ServerKind::Purpur => hosting::versions(&state.net, server.kind).await.map_err(err)?.contains(&version),
        ServerKind::Vanilla => game::ensure_vanilla(&state.net, &state.paths, &version).await.map_err(err)?.downloads.is_some_and(|d| d.server.is_some()),
        _ => !hosting::loader_versions(&state.net, server.kind, &version).await.map_err(err)?.is_empty(),
    };
    if !available {
        return Err(format!("{name}, Minecraft {version} için henüz yok"));
    }
    let dir = state.paths.hosted(&id);
    let kind = server.kind;
    tokio::task::spawn_blocking(move || safety_backup(&dir, kind)).await.map_err(text_err)?.map_err(err)?;
    update_hosted(&state, &id, |h| {
        h.version = version;
        h.loader_version = None;
        h.installed = false;
        h.start_jar.clear();
        h.start_args.clear();
    })?;
    begin_install(&app, &id, false)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSettings {
    name: String,
    memory_mb: u32,
    java_path: String,
    jvm_args: String,
    auto_restart: bool,
}

#[tauri::command]
pub fn host_save(state: State<'_, App>, id: String, settings: HostSettings) -> R<Hosted> {
    let name = settings.name.trim();
    if name.is_empty() {
        return Err("Sunucu adı boş olamaz".into());
    }
    let java = settings.java_path.trim().to_string();
    if !java.is_empty() && !Path::new(&java).exists() {
        return Err(format!("Java bulunamadı: {java}"));
    }
    let ceiling = state.total_memory_mb.max(2048);
    update_hosted(&state, &id, |h| {
        h.name = name.chars().take(40).collect();
        h.memory_mb = settings.memory_mb.clamp(1024, ceiling);
        h.java_path = java;
        h.jvm_args = settings.jvm_args.trim().to_string();
        h.auto_restart = settings.auto_restart;
    })?;
    hosted(&state, &id)
}

#[tauri::command]
pub async fn host_delete(state: State<'_, App>, id: String) -> R<()> {
    hosted(&state, &id)?;
    require_stopped(&state, &id)?;
    let dir = state.paths.hosted(&id);
    tokio::task::spawn_blocking(move || if dir.exists() { std::fs::remove_dir_all(dir) } else { Ok(()) })
        .await
        .map_err(text_err)?
        .map_err(|e| format!("Sunucu klasörü silinemedi: {e}"))?;
    state.write(|d| d.hosted.retain(|h| h.id != id))?;
    state.hosts.consoles.lock().unwrap().remove(&id);
    state.hosts.ended.lock().unwrap().remove(&id);
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Props {
    values: BTreeMap<String, String>,
    exists: bool,
}

#[tauri::command]
pub fn host_properties(state: State<'_, App>, id: String) -> R<Props> {
    hosted(&state, &id)?;
    let dir = state.paths.hosted(&id);
    let values = hosting::read_properties(&dir).into_iter().map(|(k, v)| {
        let v = hosting::normalize_property(&k, &v);
        (k, v)
    });
    Ok(Props { values: values.collect(), exists: dir.join("server.properties").exists() })
}

/// Saved right away; a running server reads them on its next start.
#[tauri::command]
pub fn host_properties_write(state: State<'_, App>, id: String, changes: BTreeMap<String, String>) -> R<()> {
    let server = hosted(&state, &id)?;
    let mut checked = BTreeMap::new();
    for (key, value) in &changes {
        checked.insert(key.clone(), hosting::check_property(key, value, &server.version).map_err(err)?);
    }
    if let Some(port) = checked.get("server-port").and_then(|p| p.parse::<u16>().ok()) {
        if other_ports(&state, &id).contains(&port) {
            return Err(format!("{port} portunu başka bir sunucun kullanıyor"));
        }
    }
    hosting::write_properties(&state.paths.hosted(&id), &checked).map_err(err)
}

// ---- Commands: players -----------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct People {
    online: Vec<String>,
    ops: Vec<Person>,
    whitelist: Vec<Person>,
    banned: Vec<Person>,
    online_mode: bool,
    whitelist_on: bool,
    running: bool,
}

#[tauri::command]
pub fn host_people(state: State<'_, App>, id: String) -> R<People> {
    hosted(&state, &id)?;
    let dir = state.paths.hosted(&id);
    let props = hosting::read_properties(&dir);
    let flag = |key: &str, default: bool| props.get(key).map_or(default, |v| v.trim() == "true");
    let (online, running) = {
        let live = state.hosts.live.lock().unwrap();
        let l = live.get(&id);
        (l.map(|l| l.players.iter().cloned().collect()).unwrap_or_default(), l.is_some_and(|l| l.state == "running"))
    };
    Ok(People {
        online,
        ops: hosting::people(&dir, List::Ops),
        whitelist: hosting::people(&dir, List::Whitelist),
        banned: hosting::people(&dir, List::Banned),
        online_mode: flag("online-mode", true),
        whitelist_on: flag("white-list", false),
        running,
    })
}

/// Adds a player to, or takes one off, the operators, the whitelist or the ban list.
#[tauri::command]
pub async fn host_person(app: AppHandle, state: State<'_, App>, id: String, list: List, add: bool, name: String) -> R<()> {
    hosted(&state, &id)?;
    let name = name.trim().to_string();
    if !hosting::valid_player(&name) {
        return Err("Geçersiz oyuncu adı".into());
    }
    if let Some(tx) = running_input(&state, &id) {
        let command = list.command(add, &name);
        log(&app, &id, format!("> {command}"));
        return tx.send(command).map_err(|_| "Sunucu komut almıyor".to_string());
    }
    if is_live(&state, &id) {
        return Err("Sunucu açılırken ya da kapanırken bekle".into());
    }
    let dir = state.paths.hosted(&id);
    if !add {
        hosting::remove_person(&dir, list, &name).map_err(err)?;
        return Ok(());
    }
    let online_mode = hosting::read_properties(&dir).get("online-mode").is_none_or(|v| v.trim() != "false");
    let (real, uuid) = if online_mode {
        hosting::account_uuid(&state.net, &name).await.map_err(err)?
    } else {
        (name.clone(), hosting::dashed(&store::offline_uuid(&name)))
    };
    hosting::add_person(&dir, list, &real, &uuid, store::now_secs()).map_err(err)
}

#[tauri::command]
pub fn host_kick(app: AppHandle, state: State<'_, App>, id: String, name: String) -> R<()> {
    if !hosting::valid_player(&name) {
        return Err("Geçersiz oyuncu adı".into());
    }
    let tx = running_input(&state, &id).ok_or("Sunucu açık değil")?;
    let command = format!("kick {name}");
    log(&app, &id, format!("> {command}"));
    tx.send(command).map_err(|_| "Sunucu komut almıyor".to_string())
}

// ---- Commands: world ---------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostWorld {
    level: String,
    world: Option<World>,
    size: u64,
    backups: Vec<HostBackup>,
}

#[tauri::command]
pub async fn host_world(state: State<'_, App>, id: String) -> R<HostWorld> {
    let server = hosted(&state, &id)?;
    let dir = state.paths.hosted(&id);
    tokio::task::spawn_blocking(move || {
        let level = hosting::level_folder(&dir)?;
        let world = worlds::read_world(&dir.join(&level), level.clone());
        let size = hosting::world_folders(&level, server.kind).iter().map(|f| extras::folder_size(&dir.join(f))).sum();
        anyhow::Ok(HostWorld { level, world, size, backups: hosting::list_backups(&dir) })
    })
    .await
    .map_err(text_err)?
    .map_err(err)
}

/// While a server runs, writes everything to disk and holds further writes so files can be copied safely.
async fn pause_saving(app: &AppHandle, id: &str, version: &str) -> bool {
    let state = app.state::<App>();
    let Some(tx) = running_input(&state, id) else { return false };
    let mark = console_total(&state, id);
    let save = if hosting::at_least(version, 1, 13) { "save-all flush" } else { "save-all" };
    for command in ["save-off", save] {
        log(app, id, format!("> {command}"));
        let _ = tx.send(command.to_string());
    }
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if console_since(&state, id, mark).iter().any(|l| l.contains("Saved the game") || l.contains("Saved the world")) {
            break;
        }
    }
    true
}

fn resume_saving(app: &AppHandle, id: &str) {
    let state = app.state::<App>();
    if let Some(tx) = running_input(&state, id) {
        log(app, id, "> save-on".into());
        let _ = tx.send("save-on".to_string());
    }
}

fn not_busy(state: &App, id: &str) -> R<()> {
    if is_live(state, id) && running_input(state, id).is_none() {
        return Err("Sunucu açılırken ya da kapanırken bekle".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn host_world_backup(app: AppHandle, state: State<'_, App>, id: String) -> R<HostBackup> {
    let server = hosted(&state, &id)?;
    not_busy(&state, &id)?;
    let dir = state.paths.hosted(&id);
    let paused = pause_saving(&app, &id, &server.version).await;
    let result = tokio::task::spawn_blocking(move || hosting::backup_world(&dir, server.kind, store::now_secs())).await;
    if paused {
        resume_saving(&app, &id);
    }
    result.map_err(text_err)?.map_err(err)
}

/// Keeps a copy of the world about to be replaced, when there is one.
fn safety_backup(dir: &Path, kind: ServerKind) -> anyhow::Result<()> {
    let level = hosting::level_folder(dir)?;
    if dir.join(&level).join("level.dat").exists() {
        hosting::backup_world(dir, kind, store::now_secs())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn host_world_restore(state: State<'_, App>, id: String, file: String) -> R<()> {
    let server = hosted(&state, &id)?;
    require_stopped(&state, &id)?;
    let dir = state.paths.hosted(&id);
    tokio::task::spawn_blocking(move || {
        safety_backup(&dir, server.kind)?;
        hosting::restore_backup(&dir, server.kind, &file)
    })
    .await
    .map_err(text_err)?
    .map_err(err)
}

/// A new world on the next start; the old one is backed up first.
#[tauri::command]
pub async fn host_world_reset(state: State<'_, App>, id: String, seed: Option<String>) -> R<()> {
    let server = hosted(&state, &id)?;
    require_stopped(&state, &id)?;
    let dir = state.paths.hosted(&id);
    if let Some(seed) = &seed {
        let value = hosting::check_property("level-seed", seed, &server.version).map_err(err)?;
        hosting::write_properties(&dir, &BTreeMap::from([("level-seed".to_string(), value)])).map_err(err)?;
    }
    tokio::task::spawn_blocking(move || {
        safety_backup(&dir, server.kind)?;
        hosting::remove_world(&dir, server.kind)
    })
    .await
    .map_err(text_err)?
    .map_err(err)
}

#[tauri::command]
pub async fn host_world_import(state: State<'_, App>, id: String, profile_id: String, folder: String) -> R<()> {
    let server = hosted(&state, &id)?;
    state.profile(&profile_id)?;
    require_stopped(&state, &id)?;
    let (dir, saves) = (state.paths.hosted(&id), state.paths.saves(&profile_id));
    tokio::task::spawn_blocking(move || {
        safety_backup(&dir, server.kind)?;
        hosting::import_world(&dir, server.kind, &saves, &folder)
    })
    .await
    .map_err(text_err)?
    .map_err(err)
}

/// Copies the server's world into a profile to play alone; returns the new world folder.
#[tauri::command]
pub async fn host_world_to_profile(app: AppHandle, state: State<'_, App>, id: String, profile_id: String) -> R<String> {
    let server = hosted(&state, &id)?;
    state.profile(&profile_id)?;
    not_busy(&state, &id)?;
    let (dir, saves) = (state.paths.hosted(&id), state.paths.saves(&profile_id));
    let paused = pause_saving(&app, &id, &server.version).await;
    let name = server.name.clone();
    let result = tokio::task::spawn_blocking(move || hosting::copy_world_to(&dir, server.kind, &saves, &name)).await;
    if paused {
        resume_saving(&app, &id);
    }
    result.map_err(text_err)?.map_err(err)
}

#[tauri::command]
pub fn host_backup_delete(state: State<'_, App>, id: String, file: String) -> R<()> {
    hosted(&state, &id)?;
    hosting::delete_backup(&state.paths.hosted(&id), &file).map_err(err)
}

// ---- Commands: mods and plugins ----------------------------------------------

fn content_dir(state: &App, server: &Hosted) -> R<PathBuf> {
    hosting::content_dir(&state.paths.hosted(&server.id), server.kind).ok_or_else(|| "Vanilla sunucuya mod ya da eklenti eklenmez".to_string())
}

#[tauri::command]
pub async fn host_content(state: State<'_, App>, id: String) -> R<Vec<LocalMod>> {
    let server = hosted(&state, &id)?;
    let Ok(dir) = content_dir(&state, &server) else { return Ok(Vec::new()) };
    let plugins = hosting::takes_plugins(server.kind);
    tokio::task::spawn_blocking(move || {
        let mut list = mods::list(&dir, Kind::Mod);
        if plugins {
            for m in &mut list {
                if let Some((name, version)) = hosting::plugin_info(&dir.join(&m.file)) {
                    if m.source.is_none() {
                        m.name = name;
                    }
                    if m.version.is_empty() {
                        m.version = version;
                    }
                }
            }
            list.sort_by_key(|m| m.name.to_lowercase());
        }
        list
    })
    .await
    .map_err(text_err)
}

/// Turning files on or off waits for a stop: the running server keeps its jars open.
#[tauri::command]
pub fn host_content_toggle(state: State<'_, App>, id: String, file: String) -> R<()> {
    let server = hosted(&state, &id)?;
    require_stopped(&state, &id)?;
    mods::toggle(&content_dir(&state, &server)?, &file).map_err(err)
}

#[tauri::command]
pub fn host_content_remove(state: State<'_, App>, id: String, file: String) -> R<()> {
    let server = hosted(&state, &id)?;
    require_stopped(&state, &id)?;
    mods::remove(&content_dir(&state, &server)?, &file).map_err(err)
}

/// Copies jars the player dropped or picked; `paths` skips the file dialog.
#[tauri::command]
pub async fn host_content_add(state: State<'_, App>, id: String, paths: Option<Vec<String>>) -> R<usize> {
    let server = hosted(&state, &id)?;
    let dir = content_dir(&state, &server)?;
    let files: Vec<PathBuf> = match paths {
        Some(list) => list.into_iter().map(PathBuf::from).collect(),
        None => {
            let title = if hosting::takes_plugins(server.kind) { "Eklenti seç (.jar)" } else { "Mod seç (.jar)" };
            match rfd::AsyncFileDialog::new().set_title(title).add_filter("Jar", &["jar"]).pick_files().await {
                Some(picked) => picked.iter().map(|f| f.path().to_path_buf()).collect(),
                None => return Ok(0),
            }
        }
    };
    tokio::task::spawn_blocking(move || mods::add_files(&dir, Kind::Mod, &files)).await.map_err(text_err)?.map_err(err)
}

fn host_ctx<'a>(state: &'a App, server: &'a Hosted, dir: &'a Path) -> Ctx<'a> {
    Ctx {
        net: &state.net,
        cf_key: "",
        dir,
        game: &server.version,
        loader: hosting::loader(server.kind).unwrap_or(Loader::Vanilla),
        kind: Kind::Mod,
        host: Some(if hosting::takes_plugins(server.kind) { Host::Plugins { purpur: server.kind == ServerKind::Purpur } } else { Host::Mods }),
    }
}

#[tauri::command]
pub async fn host_content_search(state: State<'_, App>, id: String, query: String, offset: u32) -> R<SearchResult> {
    let server = hosted(&state, &id)?;
    let dir = content_dir(&state, &server)?;
    let ctx = host_ctx(&state, &server, &dir);
    catalog::search(&ctx, "modrinth", &query, "popular", "", offset).await.map_err(err)
}

#[tauri::command]
pub async fn host_content_install(state: State<'_, App>, id: String, project: String) -> R<InstallResult> {
    let server = hosted(&state, &id)?;
    let dir = content_dir(&state, &server)?;
    let ctx = host_ctx(&state, &server, &dir);
    catalog::install(&ctx, Source::Modrinth, &project, None, None).await.map_err(err)
}

// ---- Commands: reaching the server -------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Addresses {
    port: u16,
    list: Vec<Address>,
}

#[tauri::command]
pub fn host_addresses(state: State<'_, App>, id: String) -> R<Addresses> {
    hosted(&state, &id)?;
    Ok(Addresses { port: hosting::port_of(&state.paths.hosted(&id)), list: hosting::lan_addresses() })
}

/// Puts this server in a profile's multiplayer list, as seen from this PC.
#[tauri::command]
pub fn host_add_to_profile(state: State<'_, App>, id: String, profile_id: String) -> R<()> {
    let server = hosted(&state, &id)?;
    state.profile(&profile_id)?;
    let port = hosting::port_of(&state.paths.hosted(&id));
    let address = if port == hosting::DEFAULT_PORT { "localhost".to_string() } else { format!("localhost:{port}") };
    let file = state.paths.servers_dat(&profile_id);
    if servers::list(&file).iter().any(|s| s.address.eq_ignore_ascii_case(&address)) {
        return Err("Bu sunucu o profilin listesinde zaten var".into());
    }
    servers::add(&file, &server.name, &address).map_err(err)
}

#[tauri::command]
pub fn host_open(state: State<'_, App>, id: String, what: String) -> R<()> {
    let server = hosted(&state, &id)?;
    let dir = state.paths.hosted(&id);
    let path = match what.as_str() {
        "content" => content_dir(&state, &server)?,
        "logs" => dir.join("logs"),
        "backups" => dir.join(hosting::BACKUP_DIR),
        "world" => dir.join(hosting::level_folder(&dir).map_err(err)?),
        _ => dir,
    };
    std::fs::create_dir_all(&path).map_err(text_err)?;
    std::process::Command::new("explorer").arg(&path).spawn().map_err(text_err)?;
    Ok(())
}
