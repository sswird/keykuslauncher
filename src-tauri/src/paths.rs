//! Portable layout: everything lives in `KeykusData` next to the executable.

use crate::store::Kind;
use anyhow::{anyhow, Context, Result};
use std::path::PathBuf;

#[derive(Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    pub fn portable() -> Result<Self> {
        let root = match std::env::var_os("KEYKUS_DATA") {
            Some(p) => PathBuf::from(p),
            None => std::env::current_exe()?
                .parent()
                .ok_or_else(|| anyhow!("exe klasörü bulunamadı"))?
                .join("KeykusData"),
        };
        std::fs::create_dir_all(&root)
            .with_context(|| format!("{} oluşturulamadı", root.display()))?;
        let probe = root.join(".write-test");
        std::fs::write(&probe, b"ok")
            .with_context(|| format!("{} klasörüne yazılamıyor", root.display()))?;
        let _ = std::fs::remove_file(probe);
        Ok(Self { root })
    }

    pub fn store(&self) -> PathBuf {
        self.root.join("launcher.json")
    }
    pub fn webview(&self) -> PathBuf {
        self.root.join("webview")
    }
    pub fn meta(&self) -> PathBuf {
        self.root.join("meta")
    }
    pub fn versions(&self) -> PathBuf {
        self.root.join("versions")
    }
    pub fn libraries(&self) -> PathBuf {
        self.root.join("libraries")
    }
    pub fn assets(&self) -> PathBuf {
        self.root.join("assets")
    }
    pub fn java(&self) -> PathBuf {
        self.root.join("java")
    }
    pub fn skins(&self) -> PathBuf {
        self.root.join("skins")
    }
    pub fn natives(&self, version: &str) -> PathBuf {
        self.root.join("natives").join(version)
    }
    pub fn instance(&self, profile_id: &str) -> PathBuf {
        self.root.join("instances").join(profile_id)
    }
    pub fn mods(&self, profile_id: &str) -> PathBuf {
        self.instance(profile_id).join("mods")
    }
    pub fn content(&self, profile_id: &str, kind: Kind) -> PathBuf {
        self.instance(profile_id).join(match kind {
            Kind::Mod | Kind::Modpack => "mods",
            Kind::ResourcePack => "resourcepacks",
            Kind::Shader => "shaderpacks",
        })
    }
    pub fn saves(&self, profile_id: &str) -> PathBuf {
        self.instance(profile_id).join("saves")
    }
    pub fn backups(&self, profile_id: &str) -> PathBuf {
        self.instance(profile_id).join("backups")
    }
    pub fn screenshots(&self, profile_id: &str) -> PathBuf {
        self.instance(profile_id).join("screenshots")
    }
    pub fn servers_dat(&self, profile_id: &str) -> PathBuf {
        self.instance(profile_id).join("servers.dat")
    }
    /// A hosted server's own folder, which is also its working directory.
    pub fn hosted(&self, id: &str) -> PathBuf {
        self.root.join("servers").join(id)
    }
}
