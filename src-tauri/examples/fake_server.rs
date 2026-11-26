//! Stands in for a Minecraft server in tests: prints what a real one prints and answers a few
//! console commands, but opens no port (so Windows never asks about the firewall) and no window.
//! It ignores its arguments, so a test server can use it as its "Java".

use std::io::{BufRead, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn stamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) % 86_400;
    format!("{:02}:{:02}:{:02}", secs / 3600, secs % 3600 / 60, secs % 60)
}

fn say(thread: &str, level: &str, message: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "[{}] [{thread}/{level}]: {message}", stamp());
    let _ = out.flush();
}

fn main() {
    let began = Instant::now();
    let world = std::env::current_dir().unwrap_or_default().join("world");
    say("ServerMain", "INFO", "Environment: Environment[sessionHost=https://sessionserver.mojang.com] (sahte sunucu)");
    say("Server thread", "INFO", "Starting minecraft server version 1.21.4");
    say("Server thread", "INFO", "Loading properties");
    say("Server thread", "INFO", "Starting Minecraft server on *:25565 (sahte: port açılmadı)");
    say("Server thread", "INFO", "Preparing level \"world\"");
    say("Server thread", "INFO", "Dünya hazırlanıyor: %100 · çğıöşü");
    eprintln!("[{}] [Server thread/WARN]: Bu bir uyarı satırı", stamp());
    std::thread::sleep(Duration::from_millis(900));
    let _ = std::fs::create_dir_all(&world);
    say("Server thread", "INFO", &format!("Done ({:.3}s)! For help, type \"help\"", began.elapsed().as_secs_f32()));

    let mut online: Vec<String> = Vec::new();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim().to_string();
        let (word, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
        match word {
            "stop" => {
                say("Server thread", "INFO", "Stopping server");
                say("Server thread", "INFO", "Saving players");
                say("Server thread", "INFO", "Saving worlds");
                std::thread::sleep(Duration::from_millis(300));
                std::process::exit(0);
            }
            "list" => say("Server thread", "INFO", &format!("There are {} of a max of 20 players online: {}", online.len(), online.join(", "))),
            "save-all" => {
                say("Server thread", "INFO", "Saving the game (this may take a moment!)");
                say("Server thread", "INFO", "Saved the game");
            }
            "save-off" => say("Server thread", "INFO", "Automatic saving is now disabled"),
            "save-on" => say("Server thread", "INFO", "Automatic saving is now enabled"),
            "say" => say("Server thread", "INFO", &format!("[Server] {rest}")),
            "op" => say("Server thread", "INFO", &format!("Made {rest} a server operator")),
            "kick" => {
                online.retain(|n| n != rest);
                say("Server thread", "INFO", &format!("Kicked {rest}: Kicked by an operator"));
                say("Server thread", "INFO", &format!("{rest} left the game"));
            }
            // Test-only: pretend someone connected or left.
            "join" => {
                online.push(rest.to_string());
                say("Server thread", "INFO", &format!("{rest} joined the game"));
            }
            "leave" => {
                online.retain(|n| n != rest);
                say("Server thread", "INFO", &format!("{rest} left the game"));
            }
            "crash" => {
                say("Server thread", "ERROR", "Encountered an unexpected exception");
                eprintln!("java.lang.IllegalStateException: sahte çökme");
                eprintln!("\tat net.minecraft.server.MinecraftServer.run(MinecraftServer.java:1)");
                std::process::exit(1);
            }
            "hang" => {
                // Ignores `stop` from here on, so the forced shutdown can be tested.
                say("Server thread", "WARN", "Sunucu takıldı");
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
            _ => say("Server thread", "INFO", &format!("Unknown or incomplete command: {line}")),
        }
    }
}
