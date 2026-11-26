//! Exercises the full download + launch path without the UI.
//! Usage: headless <version> <vanilla|fabric|quilt> <seconds-to-run>

use keykus::catalog::{self, Ctx};
use keykus::game;
use keykus::net::{Net, Progress, Report};
use keykus::paths::Paths;
use keykus::store::{self, Account, Kind, Loader, Profile, Settings, Source};
use std::sync::Arc;
use std::time::Duration;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let version = args.get(1).cloned().unwrap_or_else(|| "1.21.1".into());
    let loader = match args.get(2).map(String::as_str) {
        Some("fabric") => Loader::Fabric,
        Some("quilt") => Loader::Quilt,
        Some("forge") => Loader::Forge,
        Some("neoforge") => Loader::NeoForge,
        _ => Loader::Vanilla,
    };
    let seconds: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(45);
    let mod_slug = args.get(4).cloned().unwrap_or_else(|| "sodium".into());

    let paths = Paths::portable()?;
    let net = Net::new()?;
    let name = "HeadlessTest".to_string();
    let account = Account { id: "t".into(), uuid: store::offline_uuid(&name), name, ..Default::default() };
    let profile = Profile {
        id: format!("test-{version}-{}", args.get(2).map(String::as_str).unwrap_or("vanilla")),
        name: "test".into(),
        version: version.clone(),
        loader,
        ..Default::default()
    };
    let settings = Settings::default();

    if loader != Loader::Vanilla && mod_slug != "-" {
        let dir = paths.mods(&profile.id);
        let ctx = Ctx { net: &net, cf_key: "", dir: &dir, game: &version, loader, kind: Kind::Mod, host: None };
        let installed = catalog::install(&ctx, Source::Modrinth, &mod_slug, None, None).await?;
        println!("[mods] installed: {:?}", installed.files);
    }

    let report: Report = Arc::new(|p: Progress| {
        if p.total == 0 {
            println!("[stage] {}", p.stage);
        } else {
            println!("[progress] {} / {} MB", p.done / 1_048_576, p.total / 1_048_576);
        }
    });

    let prepared = game::prepare(&net, &paths, &profile, &settings, &report, false).await?;
    let cmd = game::build_command(&prepared, &profile, &account, &settings, &game::LaunchExtras::default())?;
    println!("[java] {}", cmd.java.display());

    let run = game::run(cmd, |line| println!("{line}"));
    tokio::select! {
        code = run => println!("[exit] {}", code?),
        _ = tokio::time::sleep(Duration::from_secs(seconds)) => println!("[timeout] killed after {seconds}s"),
    }
    Ok(())
}
