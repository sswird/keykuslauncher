//! Turns a dead game's logs into a plain-language cause and, where possible, a one-click fix.

use crate::mods::{normalize, LocalMod};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::SystemTime;

macro_rules! re {
    ($pattern:expr) => {{
        static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).expect("static regex"));
        &*R
    }};
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Fix {
    SetMemory { mb: u32 },
    AutoJava,
    ClearJvmArgs,
    DisableMod { file: String, name: String },
    InstallMod { dep: String },
    Repair,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub title: String,
    pub detail: String,
    pub fix: Option<Fix>,
}

/// What the analyzer needs to know about the launch that just failed.
pub struct Context<'a> {
    pub memory_mb: u32,
    pub total_memory_mb: u32,
    pub custom_java: bool,
    pub custom_jvm_args: bool,
    pub mods: &'a [LocalMod],
}

fn finding(title: &str, detail: String, fix: Option<Fix>) -> Finding {
    Finding { title: title.to_string(), detail, fix }
}

fn find_mod<'a>(cx: &'a Context, id: &str) -> Option<&'a LocalMod> {
    let wanted = normalize(id);
    cx.mods
        .iter()
        .filter(|m| m.enabled)
        .find(|m| normalize(&m.mod_id) == wanted || normalize(&m.name) == wanted || normalize(&m.slug) == wanted)
}

fn disable_fix(cx: &Context, id: &str) -> Option<Fix> {
    find_mod(cx, id).map(|m| Fix::DisableMod { file: m.file.clone(), name: m.name.clone() })
}

fn raise_memory(cx: &Context) -> Option<Fix> {
    let ceiling = cx.total_memory_mb.saturating_sub(1536);
    let target = (cx.memory_mb + 2048).min(ceiling);
    (target > cx.memory_mb).then_some(Fix::SetMemory { mb: target })
}

fn lower_memory(cx: &Context) -> Option<Fix> {
    let target = (cx.total_memory_mb / 2).clamp(1024, 8192) / 512 * 512;
    (target < cx.memory_mb).then_some(Fix::SetMemory { mb: target })
}

/// `'Fabric API' (fabric-api)` -> `fabric-api`; plain ids pass through.
fn dep_id(raw: &str) -> String {
    let raw = raw.trim().trim_matches('\'');
    match re!(r"\(([\w.-]+)\)\s*$").captures(raw) {
        Some(c) => c[1].to_string(),
        None => raw.to_string(),
    }
}

fn fabric_style(text: &str, cx: &Context, out: &mut Vec<Finding>) {
    let pattern = re!(r"Mod '([^']+)' \(([^)]+)\) \S+ requires (.+?) of (.+?), (which is missing|but only the wrong version is present: ([^!\r\n]+))!");
    for c in pattern.captures_iter(text) {
        let (name, id, wanted, dep) = (&c[1], &c[2], &c[3], dep_id(&c[4]));
        let missing = c[5].starts_with("which");
        match (dep.as_str(), missing) {
            ("java", _) => out.push(finding(
                "Java sürümü uymuyor",
                format!("{name}, {wanted} Java istiyor."),
                cx.custom_java.then_some(Fix::AutoJava),
            )),
            ("minecraft", _) => out.push(finding(
                "Mod bu oyun sürümü için değil",
                format!("{name}, Minecraft {wanted} istiyor ama profil {} sürümünde.", c.get(6).map_or("farklı", |m| m.as_str())),
                disable_fix(cx, id),
            )),
            ("fabricloader" | "quilt_loader", _) => out.push(finding(
                "Mod daha yeni bir yükleyici istiyor",
                format!("{name}, {wanted} {dep} istiyor. Profili düzenleyip yükleyici sürümünü en yeniye çek ya da modu kapat."),
                disable_fix(cx, id),
            )),
            (_, true) => out.push(finding(
                "Gerekli bir mod eksik",
                format!("{name} çalışmak için {dep} istiyor ama profilde yok."),
                Some(Fix::InstallMod { dep: dep.clone() }),
            )),
            (_, false) => out.push(finding(
                "Modlar birbirinin sürümüne uymuyor",
                format!("{name}, {dep} modunun {wanted} sürümünü istiyor; kurulu olan: {}.", c.get(6).map_or("", |m| m.as_str())),
                disable_fix(cx, id),
            )),
        }
    }
}

fn forge_style(text: &str, cx: &Context, out: &mut Vec<Finding>) {
    for c in re!(r"Mod ID: '([^']+)', Requested by: '([^']+)', Expected range: '([^']*)', Actual version: '([^']*)'").captures_iter(text) {
        let (dep, by, range, actual) = (&c[1], &c[2], &c[3], &c[4]);
        if dep == "minecraft" || dep == "forge" || dep == "neoforge" {
            out.push(finding(
                "Mod bu oyun sürümü için değil",
                format!("{by}, {dep} {range} istiyor; profilde {actual} var."),
                disable_fix(cx, by),
            ));
        } else if actual.contains("MISSING") {
            out.push(finding(
                "Gerekli bir mod eksik",
                format!("{by} çalışmak için {dep} istiyor ama profilde yok."),
                Some(Fix::InstallMod { dep: dep.to_string() }),
            ));
        } else {
            out.push(finding(
                "Modlar birbirinin sürümüne uymuyor",
                format!("{by}, {dep} modunun {range} sürümünü istiyor; kurulu olan: {actual}."),
                disable_fix(cx, by),
            ));
        }
    }
    // NeoForge's wording, with or without its markdown-style emphasis.
    for c in re!(r"(?s)Mod \*{0,2}([^*\r\n]+?)\*{0,2} requires \*{0,2}([\w.-]+)\*{0,2} [^\r\n]*\s+Currently, \*{0,2}[\w.-]+\*{0,2} is \*{0,2}not installed").captures_iter(text) {
        let (by, dep) = (c[1].trim().to_string(), c[2].to_string());
        out.push(finding(
            "Gerekli bir mod eksik",
            format!("{by} çalışmak için {dep} istiyor ama profilde yok."),
            Some(Fix::InstallMod { dep }),
        ));
    }
    for c in re!(r"Failure message: (.+?) \(([\w.-]+)\) has failed to load correctly").captures_iter(text) {
        out.push(finding(
            "Bir mod yüklenemedi",
            format!("{} açılırken hata verdi.", &c[1]),
            disable_fix(cx, &c[2]),
        ));
    }
}

/// Finds the first mod a mixin failure or crash report points at.
fn blamed_mods(text: &str, cx: &Context, out: &mut Vec<Finding>) {
    let mixin = re!(r"(?:from mod|Mixin apply for mod) ([\w.-]+)");
    if let Some(c) = mixin.captures_iter(text).find(|c| !matches!(&c[1], "minecraft" | "fabricloader" | "(unknown)")) {
        if text.contains("Mixin") || text.contains("mixin") {
            out.push(finding(
                "Bir mod oyunla uyuşmadı",
                format!("{} oyunun kodunu değiştiremedi. Genelde modun bu sürümle uyumsuz olduğu anlamına gelir.", &c[1]),
                disable_fix(cx, &c[1]),
            ));
        }
    }
    if let Some(c) = re!(r"Suspected Mods?:\s*(?:\r?\n\s*)?([^\r\n(]+?) \(([\w.-]+)\)").captures(text) {
        if &c[2] != "minecraft" {
            out.push(finding(
                "Şüpheli mod",
                format!("Çökme raporu {} modunu işaret ediyor.", c[1].trim()),
                disable_fix(cx, &c[2]),
            ));
        }
    }
}

fn graphics(text: &str, out: &mut Vec<Finding>) {
    let driver_text = "Ekran kartı sürücün eski ya da bozuk olabilir. NVIDIA, AMD veya Intel sitesinden güncelini kur; dizüstündeysen oyunu güçlü karta ata.".to_string();
    if re!(r"GLFW error 6554[23]|WGL: The driver does not appear to support OpenGL|Pixel format not accelerated|Failed to create the GLFW window|Couldn't set pixel format").is_match(text) {
        out.push(finding("Grafik sürücüsü sorunu", driver_text.clone(), None));
    }
    if let Some(c) = re!(r"(?m)^#\s*C\s+\[(ig[\w]*icd\w*|igxelp\w*|atio6axx|atig6pxx|amdvlk\w*|nvoglv64|nvoglv32|nvwgf2um\w*)\.dll").captures(text) {
        out.push(finding(
            "Grafik sürücüsü oyunu kapattı",
            format!("Çökme {}.dll içinde oldu. {driver_text}", &c[1]),
            None,
        ));
    }
    if let Some(c) = re!(r"(?m)^#\s*C\s+\[(RTSSHooks\w*|nvspcap\w*|bdcam\w*|obs-\w+)\.dll").captures(text) {
        out.push(finding(
            "Ekran kaydı ya da FPS aracı oyunu kapattı",
            format!("Çökme {}.dll içinde oldu. RivaTuner, kayıt ve overlay programlarını kapatıp tekrar dene.", &c[1]),
            None,
        ));
    }
}

fn dedupe(findings: Vec<Finding>) -> Vec<Finding> {
    let mut seen = std::collections::HashSet::new();
    findings
        .into_iter()
        .filter(|f| seen.insert((f.title.clone(), f.detail.clone())))
        .take(6)
        .collect()
}

pub fn analyze(text: &str, cx: &Context) -> Vec<Finding> {
    let mut out = Vec::new();

    if let Some(c) = re!(r"Unrecognized (?:VM )?option[: ]+'?([^'\s]+)").captures(text) {
        out.push(finding(
            "Java bir ayarı tanımadı",
            format!("{} seçeneği bu Java'da yok. JVM argümanlarını temizlemek sorunu çözer.", &c[1]),
            cx.custom_jvm_args.then_some(Fix::ClearJvmArgs),
        ));
    }
    if re!(r"Could not reserve enough space|Invalid maximum heap size|Initial heap size set to a larger value|insufficient memory for the Java Runtime|Native memory allocation \(\w+\) failed").is_match(text) {
        out.push(finding(
            "Oyuna fazla bellek verildi",
            format!("Java istenen {} MB belleği alamadı. Daha az bellek ver ya da açık programları kapat.", cx.memory_mb),
            lower_memory(cx),
        ));
    }
    if text.contains("java.lang.OutOfMemoryError") {
        out.push(finding(
            "Bellek yetmedi",
            format!("Oyuna {} MB ayrılmıştı ve bitti. Mod sayın fazlaysa belleği artır.", cx.memory_mb),
            raise_memory(cx),
        ));
    }
    if re!(r"UnsupportedClassVersionError|compiled by a more recent version|Unsupported class file major version").is_match(text) {
        out.push(finding(
            "Java sürümü uymuyor",
            "Oyun ya da bir mod daha yeni bir Java istiyor. Otomatik Java her sürüm için doğru olanı indirir.".to_string(),
            cx.custom_java.then_some(Fix::AutoJava),
        ));
    }

    fabric_style(text, cx, &mut out);
    forge_style(text, cx, &mut out);

    if re!(r"(?i)duplicate mods? found|DuplicateModsFoundException|found duplicate mods").is_match(text) {
        out.push(finding(
            "Aynı mod iki kez kurulu",
            "Modlar listesinde aynı modun iki kopyası var. Birini kapat.".to_string(),
            None,
        ));
    }

    blamed_mods(text, cx, &mut out);
    graphics(text, &mut out);

    if re!(r"zip END header not found|ZipException|Invalid or corrupt jarfile|error in opening zip file|Could not find or load main class").is_match(text) {
        out.push(finding(
            "Bozuk dosya",
            "Oyun dosyalarından biri eksik ya da bozuk inmiş. Onarım hepsini kontrol edip bozukları yeniden indirir.".to_string(),
            Some(Fix::Repair),
        ));
    }
    if re!(r"AccessDeniedException|Access is denied|Erişim engellendi").is_match(text) {
        out.push(finding(
            "Dosyaya erişilemedi",
            "Antivirüs ya da başka bir program oyun dosyalarını engelliyor olabilir. Klasörü antivirüs istisnasına ekle.".to_string(),
            None,
        ));
    }

    if out.is_empty() {
        let description = re!(r"(?m)^Description: (.+)$").captures(text).map(|c| c[1].trim().to_string());
        let cause = re!(r"(?m)^(?:Caused by: |Exception in thread \S+ )?([\w.$]+(?:Exception|Error)\b[^\r\n]*)").captures(text).map(|c| c[1].trim().to_string());
        let detail = match (description, cause) {
            (Some(d), Some(c)) => format!("{d}\n{c}"),
            (Some(d), None) => d,
            (None, Some(c)) => c,
            (None, None) => "Kayıtlarda bilinen bir sebep bulunamadı. Logu paylaşıp yardım isteyebilirsin.".to_string(),
        };
        out.push(finding("Sebebi kesin değil", detail, None));
    }
    dedupe(out)
}

/// A crash report or JVM fatal-error log written since `since`, if there is one.
pub fn newest_report(game_dir: &Path, since: SystemTime) -> Option<PathBuf> {
    let recent = |dir: &Path, wanted: fn(&str) -> bool| -> Option<(SystemTime, PathBuf)> {
        std::fs::read_dir(dir).ok()?.flatten()
            .filter(|e| wanted(&e.file_name().to_string_lossy()))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .filter(|(modified, _)| *modified >= since)
            .max_by_key(|(modified, _)| *modified)
    };
    let report = recent(&game_dir.join("crash-reports"), |n| n.ends_with(".txt"));
    let fatal = recent(game_dir, |n| n.starts_with("hs_err_pid") && n.ends_with(".log"));
    [report, fatal].into_iter().flatten().max_by_key(|(modified, _)| *modified).map(|(_, p)| p)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportFile {
    pub file: String,
    pub at: u64,
    pub size: u64,
}

pub fn list_reports(game_dir: &Path) -> Vec<ReportFile> {
    let mut out = Vec::new();
    let mut scan = |dir: PathBuf, wanted: fn(&str) -> bool, prefix: &str| {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(meta) = e.metadata() else { continue };
            if wanted(&name) {
                let at = meta.modified().ok()
                    .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                out.push(ReportFile { file: format!("{prefix}{name}"), at, size: meta.len() });
            }
        }
    };
    scan(game_dir.join("crash-reports"), |n| n.ends_with(".txt"), "crash-reports/");
    scan(game_dir.to_path_buf(), |n| n.starts_with("hs_err_pid") && n.ends_with(".log"), "");
    scan(game_dir.join("logs"), |n| n == "latest.log", "logs/");
    out.sort_by_key(|r| std::cmp::Reverse(r.at));
    out
}

/// Resolves a name from `list_reports`, refusing anything else.
pub fn resolve_report(game_dir: &Path, name: &str) -> Option<PathBuf> {
    if name == "logs/latest.log" {
        return Some(game_dir.join("logs").join("latest.log"));
    }
    let (dir, file) = match name.strip_prefix("crash-reports/") {
        Some(file) => (game_dir.join("crash-reports"), file),
        None => (game_dir.to_path_buf(), name),
    };
    let plain = Path::new(file).file_name().and_then(|n| n.to_str()) == Some(file);
    let allowed = file.ends_with(".txt") || (file.starts_with("hs_err_pid") && file.ends_with(".log"));
    (plain && allowed).then(|| dir.join(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(name: &str, id: &str) -> LocalMod {
        LocalMod {
            file: format!("{id}.jar"), name: name.into(), version: String::new(), enabled: true, size: 0,
            mod_id: id.into(), source: None, project: String::new(), slug: String::new(), icon: String::new(),
        }
    }

    fn cx(mods: &[LocalMod]) -> Context<'_> {
        Context { memory_mb: 4096, total_memory_mb: 16384, custom_java: true, custom_jvm_args: true, mods }
    }

    #[test]
    fn out_of_memory_offers_more_memory() {
        let f = analyze("java.lang.OutOfMemoryError: Java heap space", &cx(&[]));
        assert_eq!(f[0].fix, Some(Fix::SetMemory { mb: 6144 }));
    }

    #[test]
    fn too_much_memory_offers_less() {
        let c = Context { memory_mb: 32768, total_memory_mb: 8192, custom_java: false, custom_jvm_args: false, mods: &[] };
        let f = analyze("Error occurred during initialization of VM\nCould not reserve enough space for 33554432KB object heap", &c);
        assert_eq!(f[0].title, "Oyuna fazla bellek verildi");
        assert_eq!(f[0].fix, Some(Fix::SetMemory { mb: 4096 }));
    }

    #[test]
    fn bad_jvm_flag() {
        let f = analyze("Unrecognized VM option 'UseFoo'\nError: Could not create the Java Virtual Machine.", &cx(&[]));
        assert_eq!(f[0].fix, Some(Fix::ClearJvmArgs));
        assert!(f[0].detail.contains("UseFoo"));
    }

    #[test]
    fn java_version() {
        let f = analyze("java.lang.UnsupportedClassVersionError: x has been compiled by a more recent version of the Java Runtime", &cx(&[]));
        assert_eq!(f[0].fix, Some(Fix::AutoJava));
    }

    #[test]
    fn fabric_missing_dependency() {
        let log = "Mod resolution encountered an incompatible mod set!\nMore details:\n\t - Mod 'Mod Menu' (modmenu) 11.0.3 requires any version of fabric-screen-api-v1, which is missing!";
        let f = analyze(log, &cx(&[]));
        assert_eq!(f[0].title, "Gerekli bir mod eksik");
        assert_eq!(f[0].fix, Some(Fix::InstallMod { dep: "fabric-screen-api-v1".into() }));
    }

    #[test]
    fn fabric_wrong_game_version_disables_the_mod() {
        let mods = [local("Old Mod", "oldmod")];
        let log = " - Mod 'Old Mod' (oldmod) 1.0 requires version 1.20.1 of minecraft, but only the wrong version is present: 1.21.1!";
        let f = analyze(log, &cx(&mods));
        assert_eq!(f[0].title, "Mod bu oyun sürümü için değil");
        assert_eq!(f[0].fix, Some(Fix::DisableMod { file: "oldmod.jar".into(), name: "Old Mod".into() }));
    }

    #[test]
    fn forge_missing_dependency() {
        let log = "Missing or unsupported mandatory dependencies:\n\tMod ID: 'geckolib', Requested by: 'alexsmobs', Expected range: '[4.0,)', Actual version: '[MISSING]'";
        let f = analyze(log, &cx(&[]));
        assert_eq!(f[0].fix, Some(Fix::InstallMod { dep: "geckolib".into() }));
    }

    #[test]
    fn neoforge_missing_dependency() {
        let log = "Mod **Create** requires **ponder** 1.0 or above\nCurrently, **ponder** is **not installed**";
        let f = analyze(log, &cx(&[]));
        assert_eq!(f[0].fix, Some(Fix::InstallMod { dep: "ponder".into() }));
    }

    #[test]
    fn forge_failed_mod_can_be_disabled() {
        let mods = [local("Alex's Mobs", "alexsmobs")];
        let f = analyze("\tFailure message: Alex's Mobs (alexsmobs) has failed to load correctly", &cx(&mods));
        assert!(matches!(f[0].fix, Some(Fix::DisableMod { .. })));
    }

    #[test]
    fn mixin_failure_names_the_mod() {
        let mods = [local("Bad Mod", "badmod")];
        let log = "org.spongepowered.asm.mixin.injection.throwables.InjectionError: Critical injection failure in badmod.mixins.json:FooMixin from mod badmod";
        let f = analyze(log, &cx(&mods));
        assert_eq!(f[0].title, "Bir mod oyunla uyuşmadı");
        assert!(matches!(f[0].fix, Some(Fix::DisableMod { .. })));
    }

    #[test]
    fn graphics_driver_from_fatal_log() {
        let f = analyze("# Problematic frame:\n# C  [ig9icd64.dll+0x123]", &cx(&[]));
        assert_eq!(f[0].title, "Grafik sürücüsü oyunu kapattı");
    }

    #[test]
    fn corrupt_files_offer_repair() {
        let f = analyze("java.util.zip.ZipException: zip END header not found", &cx(&[]));
        assert_eq!(f[0].fix, Some(Fix::Repair));
    }

    #[test]
    fn unknown_crash_reports_the_description() {
        let f = analyze("---- Minecraft Crash Report ----\nDescription: Rendering overlay\n\njava.lang.NullPointerException: boom\n", &cx(&[]));
        assert_eq!(f[0].title, "Sebebi kesin değil");
        assert!(f[0].detail.contains("Rendering overlay") && f[0].detail.contains("NullPointerException"));
    }

    #[test]
    fn report_names_cannot_escape() {
        let dir = Path::new("g");
        assert!(resolve_report(dir, "crash-reports/crash-1.txt").is_some());
        assert!(resolve_report(dir, "hs_err_pid12.log").is_some());
        assert!(resolve_report(dir, "crash-reports/../secret.txt").is_none());
        assert!(resolve_report(dir, "launcher.json").is_none());
    }
}
