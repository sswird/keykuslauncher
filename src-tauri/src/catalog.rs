//! Modrinth and CurseForge behind one set of types: search, details, files, install, updates.

use crate::mods::{self, Duplicate, Entry, LocalMod};
use crate::net::{Download, Net};
use crate::store::{Kind, Loader, Source};
use anyhow::{bail, Result};
use futures_util::{stream, StreamExt};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const MODRINTH: &str = "https://api.modrinth.com/v2";
const CURSEFORGE: &str = "https://api.curseforge.com";
const MINECRAFT_GAME_ID: u32 = 432;
const PAGE: u32 = 30;

fn cf_base() -> String {
    std::env::var("KEYKUS_CF_BASE").unwrap_or_else(|_| CURSEFORGE.to_string())
}

/// What a hosted server takes: mods that run on a server, or Bukkit-style plugins.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Host {
    Mods,
    Plugins { purpur: bool },
}

/// Everything a remote call needs to know about the profile it's acting for.
pub struct Ctx<'a> {
    pub net: &'a Net,
    pub cf_key: &'a str,
    pub dir: &'a Path,
    pub game: &'a str,
    pub loader: Loader,
    pub kind: Kind,
    /// Set when the files are for a hosted server rather than a profile.
    pub host: Option<Host>,
}

impl Ctx<'_> {
    fn require_key(&self) -> Result<()> {
        if self.cf_key.is_empty() {
            bail!("CurseForge için Ayarlar'dan API anahtarı girmelisin");
        }
        Ok(())
    }

    async fn cf<T: serde::de::DeserializeOwned>(&self, path_and_query: &str) -> Result<T> {
        self.require_key()?;
        self.net.json_keyed(&format!("{}{path_and_query}", cf_base()), "x-api-key", self.cf_key).await
    }

    fn has_loader_filter(&self) -> bool {
        matches!(self.host, Some(Host::Plugins { .. })) || (matches!(self.kind, Kind::Mod | Kind::Modpack) && self.loader != Loader::Vanilla)
    }

    /// Modrinth's loader tags for this target.
    fn loader_tags(&self) -> &'static [&'static str] {
        match self.host {
            Some(Host::Plugins { purpur: true }) => &["paper", "spigot", "bukkit", "purpur"],
            Some(Host::Plugins { purpur: false }) => &["paper", "spigot", "bukkit"],
            _ => modrinth_loaders(self.loader),
        }
    }

    async fn installed(&self) -> Vec<LocalMod> {
        let (dir, kind) = (self.dir.to_path_buf(), self.kind);
        tokio::task::spawn_blocking(move || mods::list(&dir, kind)).await.unwrap_or_default()
    }
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_string()
}

fn modrinth_loaders(loader: Loader) -> &'static [&'static str] {
    match loader {
        Loader::Vanilla => &[],
        Loader::Fabric => &["fabric"],
        Loader::Quilt => &["quilt", "fabric"],
        Loader::Forge => &["forge"],
        Loader::NeoForge => &["neoforge"],
    }
}

/// Quilt runs Fabric mods and CurseForge's filter takes a single loader, so ask for Fabric's.
fn cf_loader(loader: Loader) -> Option<u32> {
    match loader {
        Loader::Vanilla => None,
        Loader::Fabric | Loader::Quilt => Some(4),
        Loader::Forge => Some(1),
        Loader::NeoForge => Some(6),
    }
}

fn cf_class(kind: Kind) -> u32 {
    match kind {
        Kind::Mod => 6,
        Kind::ResourcePack => 12,
        Kind::Shader => 6552,
        Kind::Modpack => 4471,
    }
}

fn modrinth_type(kind: Kind) -> &'static str {
    match kind {
        Kind::Mod => "mod",
        Kind::ResourcePack => "resourcepack",
        Kind::Shader => "shader",
        Kind::Modpack => "modpack",
    }
}

// ---- Search ----------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AltSource {
    pub source: Source,
    pub id: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub source: Source,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon: String,
    pub downloads: u64,
    pub installed: bool,
    /// Where the same mod is already installed from, if it's a different origin.
    pub duplicate_of: Option<String>,
    /// The same project on the other site.
    pub alt: Option<AltSource>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub hits: Vec<Hit>,
    pub has_more: bool,
    pub needs_key: bool,
    pub notices: Vec<String>,
}

async fn search_modrinth(ctx: &Ctx<'_>, query: &str, sort: &str, category: &str, offset: u32) -> Result<(Vec<Hit>, bool)> {
    let project_type = if matches!(ctx.host, Some(Host::Plugins { .. })) { "plugin" } else { modrinth_type(ctx.kind) };
    let mut facets = vec![serde_json::json!([format!("project_type:{project_type}")])];
    if !ctx.game.is_empty() {
        facets.push(serde_json::json!([format!("versions:{}", ctx.game)]));
    }
    if ctx.has_loader_filter() {
        let cats: Vec<String> = ctx.loader_tags().iter().map(|l| format!("categories:{l}")).collect();
        facets.push(serde_json::json!(cats));
    }
    if ctx.host == Some(Host::Mods) {
        // Client-only mods (minimaps, shaders) do nothing on a server, or stop it from starting.
        facets.push(serde_json::json!(["server_side:required", "server_side:optional"]));
    }
    if !category.is_empty() {
        facets.push(serde_json::json!([format!("categories:{category}")]));
    }
    let index = match sort {
        "new" => "newest",
        "updated" => "updated",
        _ if query.trim().is_empty() => "downloads",
        _ => "relevance",
    };
    let url = format!(
        "{MODRINTH}/search?limit={PAGE}&offset={offset}&index={index}&query={}&facets={}",
        urlencoding::encode(query.trim()),
        urlencoding::encode(&Value::Array(facets).to_string()),
    );
    let res: Value = ctx.net.json(&url).await?;
    let hits: Vec<Hit> = res["hits"].as_array().into_iter().flatten().map(|h| Hit {
        source: Source::Modrinth,
        id: text(h, "project_id"),
        slug: text(h, "slug"),
        title: text(h, "title"),
        description: text(h, "description"),
        author: text(h, "author"),
        icon: text(h, "icon_url"),
        downloads: h["downloads"].as_u64().unwrap_or(0),
        installed: false,
        duplicate_of: None,
        alt: None,
    }).collect();
    let more = hits.len() as u32 == PAGE;
    Ok((hits, more))
}

fn cf_hit(m: &Value) -> Hit {
    Hit {
        source: Source::CurseForge,
        id: m["id"].as_u64().unwrap_or(0).to_string(),
        slug: text(m, "slug"),
        title: text(m, "name"),
        description: text(m, "summary"),
        author: m["authors"][0]["name"].as_str().unwrap_or("").to_string(),
        icon: m["logo"]["thumbnailUrl"].as_str().or(m["logo"]["url"].as_str()).unwrap_or("").to_string(),
        downloads: m["downloadCount"].as_f64().unwrap_or(0.0) as u64,
        installed: false,
        duplicate_of: None,
        alt: None,
    }
}

/// CurseForge has its own category ids, so they're looked up by name when needed.
async fn cf_category(ctx: &Ctx<'_>, category: &str) -> Result<Option<u64>> {
    let keyword = match category {
        "optimization" => "performance",
        "adventure" => "adventure",
        "magic" => "magic",
        "technology" => "tech",
        "storage" => "storage",
        "worldgen" => "world gen",
        "library" => "api",
        "decoration" => "cosmetic",
        "equipment" => "armor",
        "food" => "food",
        "utility" => "utility",
        "mobs" => "mobs",
        "quests" => "quests",
        "multiplayer" => "multiplayer",
        "lightweight" => "small",
        "kitchen-sink" => "extra large",
        _ => return Ok(None),
    };
    let res: Value = ctx.cf(&format!("/v1/categories?gameId={MINECRAFT_GAME_ID}&classId={}", cf_class(ctx.kind))).await?;
    Ok(res["data"].as_array().into_iter().flatten()
        .find(|c| c["name"].as_str().is_some_and(|n| n.to_lowercase().contains(keyword)))
        .and_then(|c| c["id"].as_u64()))
}

async fn search_curseforge(ctx: &Ctx<'_>, query: &str, sort: &str, category: &str, offset: u32) -> Result<(Vec<Hit>, bool)> {
    let sort_field = match sort {
        "new" => 11,
        "updated" => 3,
        _ => 2,
    };
    let mut path = format!(
        "/v1/mods/search?gameId={MINECRAFT_GAME_ID}&classId={}&sortField={sort_field}&sortOrder=desc&pageSize={PAGE}&index={offset}&searchFilter={}",
        cf_class(ctx.kind),
        urlencoding::encode(query.trim()),
    );
    if !ctx.game.is_empty() {
        path.push_str(&format!("&gameVersion={}", urlencoding::encode(ctx.game)));
    }
    if ctx.has_loader_filter() {
        if let Some(loader) = cf_loader(ctx.loader) {
            path.push_str(&format!("&modLoaderType={loader}"));
        }
    }
    if !category.is_empty() {
        // A category CurseForge doesn't have should show nothing, not everything.
        match cf_category(ctx, category).await? {
            Some(id) => path.push_str(&format!("&categoryId={id}")),
            None => return Ok((Vec::new(), false)),
        }
    }
    let res: Value = ctx.cf(&path).await?;
    let hits: Vec<Hit> = res["data"].as_array().into_iter().flatten().map(cf_hit).collect();
    let more = hits.len() as u32 == PAGE;
    Ok((hits, more))
}

/// Alternates the two lists and folds the same project on both sites into one row.
fn merge_hits(modrinth: Vec<Hit>, curseforge: Vec<Hit>) -> Vec<Hit> {
    let mut out: Vec<Hit> = Vec::with_capacity(modrinth.len() + curseforge.len());
    let mut seen: HashMap<String, usize> = HashMap::new();
    let (mut a, mut b) = (modrinth.into_iter(), curseforge.into_iter());
    loop {
        let (x, y) = (a.next(), b.next());
        if x.is_none() && y.is_none() {
            return out;
        }
        for hit in x.into_iter().chain(y) {
            let names = [mods::normalize(&hit.slug), mods::normalize(&hit.title)];
            let existing = names.iter().find_map(|n| seen.get(n).copied());
            match existing {
                Some(i) if out[i].source != hit.source && out[i].alt.is_none() => {
                    out[i].alt = Some(AltSource { source: hit.source, id: hit.id });
                }
                Some(_) => {}
                None => {
                    for n in names {
                        if n.len() >= 3 {
                            seen.insert(n, out.len());
                        }
                    }
                    out.push(hit);
                }
            }
        }
    }
}

fn origin_name(source: Option<Source>) -> String {
    source.map(|s| s.as_str().to_string()).unwrap_or_else(|| "local".to_string())
}

fn label_hits(hits: &mut [Hit], installed: &[LocalMod]) {
    let own = |source: Source, id: &str| installed.iter().any(|m| m.source == Some(source) && m.project == id);
    let names = mods::installed_names(installed);
    for hit in hits {
        hit.installed = own(hit.source, &hit.id)
            || hit.alt.as_ref().is_some_and(|a| own(a.source, &a.id));
        if !hit.installed {
            hit.duplicate_of = [&hit.slug, &hit.title]
                .iter()
                .find_map(|n| names.get(&mods::normalize(n)))
                .map(|s| origin_name(*s));
        }
    }
}

pub async fn search(ctx: &Ctx<'_>, source: &str, query: &str, sort: &str, category: &str, offset: u32) -> Result<SearchResult> {
    let want_m = source != "curseforge";
    let want_c = source != "modrinth";
    let needs_key = want_c && ctx.cf_key.is_empty();

    let (m, c) = tokio::join!(
        async {
            if want_m { Some(search_modrinth(ctx, query, sort, category, offset).await) } else { None }
        },
        async {
            if want_c && !needs_key { Some(search_curseforge(ctx, query, sort, category, offset).await) } else { None }
        },
    );

    let mut notices = Vec::new();
    let mut take = |r: Option<Result<(Vec<Hit>, bool)>>, name: &str| match r {
        Some(Ok(v)) => v,
        Some(Err(e)) => {
            notices.push(format!("{name}'e ulaşılamadı: {e:#}"));
            (Vec::new(), false)
        }
        None => (Vec::new(), false),
    };
    let (mh, mm) = take(m, "Modrinth");
    let (ch, cm) = take(c, "CurseForge");

    let mut hits = merge_hits(mh, ch);
    label_hits(&mut hits, &ctx.installed().await);
    Ok(SearchResult { hits, has_more: mm || cm, needs_key, notices })
}

// ---- Details ---------------------------------------------------------------

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GalleryImage {
    pub url: String,
    pub title: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub label: String,
    pub url: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub source: Source,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub summary: String,
    pub author: String,
    pub icon: String,
    pub downloads: u64,
    pub url: String,
    pub body_html: String,
    pub gallery: Vec<GalleryImage>,
    pub links: Vec<Link>,
    pub categories: Vec<String>,
    pub license: String,
    pub updated: String,
}

/// Project pages are written by strangers and rendered next to the launcher's backend
/// bridge, so nothing reaches the page without passing this allowlist.
pub fn sanitize(html: &str) -> String {
    ammonia::Builder::default()
        .url_schemes(HashSet::from(["http", "https"]))
        .url_relative(ammonia::UrlRelative::Deny)
        .clean(html)
        .to_string()
}

pub fn render_markdown(md: &str) -> String {
    use pulldown_cmark::{html, Options, Parser};
    let mut out = String::new();
    html::push_html(&mut out, Parser::new_ext(md, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH));
    sanitize(&out)
}

fn modrinth_base() -> String {
    std::env::var("KEYKUS_MR_BASE").unwrap_or_else(|_| MODRINTH.to_string())
}

/// What changed in one version, as HTML that has been through `sanitize`. Empty when the author wrote nothing.
pub async fn changelog(net: &Net, cf_key: &str, source: Source, project: &str, version: &str) -> Result<String> {
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric());
    if !plain(project) || !plain(version) {
        bail!("geçersiz sürüm");
    }
    match source {
        Source::Modrinth => {
            let v: Value = net.json(&format!("{}/version/{version}", modrinth_base())).await?;
            Ok(render_markdown(v["changelog"].as_str().unwrap_or("")))
        }
        Source::CurseForge => {
            if cf_key.is_empty() {
                bail!("CurseForge için Ayarlar'dan API anahtarı girmelisin");
            }
            let v: Value = net.json_keyed(&format!("{}/v1/mods/{project}/files/{version}/changelog", cf_base()), "x-api-key", cf_key).await?;
            Ok(sanitize(v["data"].as_str().unwrap_or("")))
        }
    }
}

fn link(links: &mut Vec<Link>, label: &str, url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        links.push(Link { label: label.to_string(), url: url.to_string() });
    }
}

async fn detail_modrinth(net: &Net, id: &str) -> Result<Detail> {
    let encoded = urlencoding::encode(id);
    let (project_url, members_url) = (format!("{MODRINTH}/project/{encoded}"), format!("{MODRINTH}/project/{encoded}/members"));
    let (project, members) = tokio::join!(net.json::<Value>(&project_url), net.json::<Value>(&members_url));
    let p = project?;
    let author = members.ok()
        .and_then(|m| m.as_array().and_then(|list| {
            list.iter().find(|x| x["role"] == "Owner").or(list.first())
                .and_then(|x| x["user"]["username"].as_str().map(str::to_string))
        }))
        .unwrap_or_default();

    let mut links = Vec::new();
    link(&mut links, "Kaynak kod", p["source_url"].as_str().unwrap_or(""));
    link(&mut links, "Wiki", p["wiki_url"].as_str().unwrap_or(""));
    link(&mut links, "Hata bildir", p["issues_url"].as_str().unwrap_or(""));
    link(&mut links, "Discord", p["discord_url"].as_str().unwrap_or(""));

    let slug = text(&p, "slug");
    Ok(Detail {
        source: Source::Modrinth,
        id: text(&p, "id"),
        title: text(&p, "title"),
        summary: text(&p, "description"),
        author,
        icon: text(&p, "icon_url"),
        downloads: p["downloads"].as_u64().unwrap_or(0),
        url: format!("https://modrinth.com/{}/{slug}", p["project_type"].as_str().unwrap_or("mod")),
        slug,
        body_html: render_markdown(p["body"].as_str().unwrap_or("")),
        gallery: p["gallery"].as_array().into_iter().flatten()
            .map(|g| GalleryImage { url: text(g, "url"), title: text(g, "title") })
            .collect(),
        links,
        categories: p["categories"].as_array().into_iter().flatten()
            .filter_map(|c| c.as_str().map(str::to_string))
            .collect(),
        license: p["license"]["name"].as_str().filter(|s| !s.is_empty())
            .or(p["license"]["id"].as_str())
            .unwrap_or("").to_string(),
        updated: text(&p, "updated"),
    })
}

async fn detail_curseforge(ctx: &Ctx<'_>, id: &str) -> Result<Detail> {
    let (project_path, body_path) = (
        format!("/v1/mods/{}", urlencoding::encode(id)),
        format!("/v1/mods/{}/description", urlencoding::encode(id)),
    );
    let (project, body) = tokio::join!(ctx.cf::<Value>(&project_path), ctx.cf::<Value>(&body_path));
    let project = project?;
    let m = &project["data"];
    let hit = cf_hit(m);
    let site = m["links"]["websiteUrl"].as_str().unwrap_or("").to_string();

    let mut links = Vec::new();
    link(&mut links, "Kaynak kod", m["links"]["sourceUrl"].as_str().unwrap_or(""));
    link(&mut links, "Wiki", m["links"]["wikiUrl"].as_str().unwrap_or(""));
    link(&mut links, "Hata bildir", m["links"]["issuesUrl"].as_str().unwrap_or(""));

    Ok(Detail {
        source: Source::CurseForge,
        id: hit.id,
        slug: hit.slug,
        title: hit.title,
        summary: hit.description,
        author: hit.author,
        icon: m["logo"]["url"].as_str().map(str::to_string).unwrap_or(hit.icon),
        downloads: hit.downloads,
        url: site,
        body_html: sanitize(body.ok().as_ref().and_then(|b| b["data"].as_str()).unwrap_or("")),
        gallery: m["screenshots"].as_array().into_iter().flatten()
            .map(|g| GalleryImage { url: text(g, "url"), title: text(g, "title") })
            .collect(),
        links,
        categories: m["categories"].as_array().into_iter().flatten()
            .map(|c| text(c, "name"))
            .collect(),
        license: String::new(),
        updated: text(m, "dateModified"),
    })
}

pub async fn detail(ctx: &Ctx<'_>, source: Source, id: &str) -> Result<Detail> {
    match source {
        Source::Modrinth => detail_modrinth(ctx.net, id).await,
        Source::CurseForge => detail_curseforge(ctx, id).await,
    }
}

// ---- Files -----------------------------------------------------------------

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileVersion {
    pub id: String,
    pub name: String,
    pub channel: String,
    pub date: String,
    pub game_versions: Vec<String>,
    pub filename: String,
    pub size: u64,
    /// Absent when a CurseForge author has opted out of third-party downloads.
    pub url: Option<String>,
    #[serde(skip)]
    pub sha1: Option<String>,
    #[serde(skip)]
    pub deps: Vec<String>,
}

async fn versions_modrinth(ctx: &Ctx<'_>, project: &str) -> Result<Vec<FileVersion>> {
    let mut url = format!("{MODRINTH}/project/{}/version?include_changelog=false", urlencoding::encode(project));
    if !ctx.game.is_empty() {
        let games = serde_json::to_string(&[ctx.game])?;
        url.push_str(&format!("&game_versions={}", urlencoding::encode(&games)));
    }
    if ctx.has_loader_filter() {
        let loaders = serde_json::to_string(ctx.loader_tags())?;
        url.push_str(&format!("&loaders={}", urlencoding::encode(&loaders)));
    }
    let list: Vec<Value> = ctx.net.json(&url).await?;
    Ok(list.iter().filter_map(|v| {
        let files = v["files"].as_array()?;
        let file = files.iter().find(|f| f["primary"].as_bool().unwrap_or(false)).or(files.first())?;
        Some(FileVersion {
            id: text(v, "id"),
            name: v["name"].as_str().or(v["version_number"].as_str()).unwrap_or("").to_string(),
            channel: text(v, "version_type"),
            date: text(v, "date_published"),
            game_versions: v["game_versions"].as_array().into_iter().flatten()
                .filter_map(|g| g.as_str().map(str::to_string)).collect(),
            filename: text(file, "filename"),
            size: file["size"].as_u64().unwrap_or(0),
            url: file["url"].as_str().map(str::to_string),
            sha1: file["hashes"]["sha1"].as_str().map(str::to_string),
            deps: v["dependencies"].as_array().into_iter().flatten()
                .filter(|d| d["dependency_type"] == "required")
                .filter_map(|d| d["project_id"].as_str().map(str::to_string))
                .collect(),
        })
    }).collect())
}

async fn versions_curseforge(ctx: &Ctx<'_>, project: &str) -> Result<Vec<FileVersion>> {
    let mut path = format!("/v1/mods/{}/files?pageSize=50", urlencoding::encode(project));
    if !ctx.game.is_empty() {
        path.push_str(&format!("&gameVersion={}", urlencoding::encode(ctx.game)));
    }
    if ctx.has_loader_filter() {
        if let Some(loader) = cf_loader(ctx.loader) {
            path.push_str(&format!("&modLoaderType={loader}"));
        }
    }
    let res: Value = ctx.cf(&path).await?;
    let mut list: Vec<FileVersion> = res["data"].as_array().into_iter().flatten().map(|f| FileVersion {
        id: f["id"].as_u64().unwrap_or(0).to_string(),
        name: text(f, "displayName"),
        channel: match f["releaseType"].as_u64() {
            Some(2) => "beta",
            Some(3) => "alpha",
            _ => "release",
        }.to_string(),
        date: text(f, "fileDate"),
        // This list also carries tags like "Forge" and "Client".
        game_versions: f["gameVersions"].as_array().into_iter().flatten()
            .filter_map(|g| g.as_str().filter(|s| s.starts_with(|c: char| c.is_ascii_digit())).map(str::to_string))
            .collect(),
        filename: text(f, "fileName"),
        size: f["fileLength"].as_u64().unwrap_or(0),
        url: f["downloadUrl"].as_str().map(str::to_string),
        sha1: f["hashes"].as_array().into_iter().flatten()
            .find(|h| h["algo"] == 1)
            .and_then(|h| h["value"].as_str().map(str::to_string)),
        deps: f["dependencies"].as_array().into_iter().flatten()
            .filter(|d| d["relationType"] == 3)
            .filter_map(|d| d["modId"].as_u64().map(|i| i.to_string()))
            .collect(),
    }).collect();
    list.sort_by(|a, b| b.date.cmp(&a.date));
    Ok(list)
}

pub async fn versions(ctx: &Ctx<'_>, source: Source, project: &str) -> Result<Vec<FileVersion>> {
    match source {
        Source::Modrinth => versions_modrinth(ctx, project).await,
        Source::CurseForge => versions_curseforge(ctx, project).await,
    }
}

/// Newest stable file; an alpha or beta only when nothing else exists.
pub fn pick_best(list: &[FileVersion]) -> Option<&FileVersion> {
    list.iter().find(|v| v.channel == "release").or(list.first())
}

// ---- Install ---------------------------------------------------------------

pub struct Meta {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub icon: String,
}

/// `id` may be a slug; `Meta::id` is always the canonical project id.
pub async fn project_meta(ctx: &Ctx<'_>, source: Source, id: &str) -> Result<Meta> {
    match source {
        Source::Modrinth => {
            let p: Value = ctx.net.json(&format!("{MODRINTH}/project/{}", urlencoding::encode(id))).await?;
            Ok(Meta { id: text(&p, "id"), slug: text(&p, "slug"), title: text(&p, "title"), icon: text(&p, "icon_url") })
        }
        Source::CurseForge => {
            let res: Value = ctx.cf(&format!("/v1/mods/{}", urlencoding::encode(id))).await?;
            let hit = cf_hit(&res["data"]);
            Ok(Meta { id: hit.id, slug: hit.slug, title: hit.title, icon: hit.icon })
        }
    }
}

pub async fn check_duplicate(ctx: &Ctx<'_>, source: Source, project: &str, slug: &str, title: &str) -> Option<Duplicate> {
    mods::find_duplicate(&ctx.installed().await, source, project, slug, title)
}

pub fn allowed_download(source: Source, url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else { return false };
    let host = parsed.host_str().unwrap_or("");
    // Only for the local stand-in API used when testing without a real key.
    if std::env::var_os("KEYKUS_CF_BASE").is_some() && host == "127.0.0.1" {
        return true;
    }
    parsed.scheme() == "https"
        && match source {
            Source::Modrinth => host == "cdn.modrinth.com",
            Source::CurseForge => host == "forgecdn.net" || host.ends_with(".forgecdn.net"),
        }
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub files: Vec<String>,
    pub warnings: Vec<String>,
}

fn remove_any(dir: &Path, file: &str) -> bool {
    let plain = dir.join(file);
    let disabled = dir.join(format!("{file}{}", mods::DISABLED));
    let was_disabled = disabled.exists();
    let _ = std::fs::remove_file(plain);
    let _ = std::fs::remove_file(disabled);
    was_disabled
}

/// Installs a project and its required dependencies.
/// `version` pins a file; `replace` is an installed file this one takes over from.
pub async fn install(
    ctx: &Ctx<'_>,
    source: Source,
    project: &str,
    version: Option<&str>,
    replace: Option<&str>,
) -> Result<InstallResult> {
    tokio::fs::create_dir_all(ctx.dir).await?;
    let mut index = mods::read_index(ctx.dir);
    let mut result = InstallResult::default();
    let mut visited = HashSet::new();
    let mut queue = vec![(project.to_string(), true)];

    if let Some(file) = replace {
        mods::safe_child(ctx.dir, file)?;
    }

    while let Some((requested, root)) = queue.pop() {
        let meta = project_meta(ctx, source, &requested).await?;
        let id = meta.id.clone();
        let key = mods::index_key(source, &id);
        if !visited.insert(key.clone()) || (!root && index.contains_key(&key)) {
            continue;
        }

        if !root {
            // A dependency already satisfied from the other site must not be fetched twice.
            let satisfied = check_duplicate(ctx, source, &id, &meta.slug, &meta.title).await.is_some();
            if satisfied {
                continue;
            }
        }

        let list = versions(ctx, source, &id).await?;
        let chosen = match (root, version) {
            (true, Some(v)) => list.iter().find(|f| f.id == v),
            _ => pick_best(&list),
        };
        let Some(file) = chosen else {
            if root {
                bail!("Bu içerik {} sürümünde yok", ctx.game);
            }
            result.warnings.push(format!("{} bu sürüm için bulunamadı", meta.title));
            continue;
        };

        let Some(url) = file.url.clone() else {
            let message = format!("{} yazarı launcher'dan indirmeye izin vermiyor. Sayfasından indirip buraya sürükleyebilirsin.", meta.title);
            if root {
                bail!(message);
            }
            result.warnings.push(message);
            continue;
        };
        if !allowed_download(source, &url) {
            bail!("Güvenilmeyen indirme adresi: {url}");
        }

        let target: PathBuf = mods::safe_child(ctx.dir, &file.filename)?;
        ctx.net.fetch(&Download { url, path: target.clone(), sha1: file.sha1.clone(), size: Some(file.size).filter(|s| *s > 0) }).await?;

        let mut keep_disabled = false;
        if let Some(old) = index.get(&key).filter(|e| e.file != file.filename).cloned() {
            keep_disabled = mods::stash_for_undo(ctx.dir, &key, &old, &file.filename)?;
        }
        if root {
            if let Some(old) = replace.filter(|f| *f != file.filename) {
                let plain = old.strip_suffix(mods::DISABLED).unwrap_or(old);
                remove_any(ctx.dir, plain);
                index.retain(|_, e| e.file != plain);
            }
        }
        if keep_disabled {
            std::fs::rename(&target, ctx.dir.join(format!("{}{}", file.filename, mods::DISABLED)))?;
        }

        index.insert(key, Entry {
            source,
            project: id.clone(),
            version: file.id.clone(),
            file: file.filename.clone(),
            title: meta.title,
            slug: meta.slug,
            icon: meta.icon,
        });
        result.files.push(file.filename.clone());
        queue.extend(file.deps.iter().cloned().map(|d| (d, false)));
    }

    mods::write_index(ctx.dir, &index)?;
    Ok(result)
}

// ---- One-click performance -------------------------------------------------

fn performance_mods(loader: Loader) -> &'static [&'static str] {
    match loader {
        Loader::Fabric | Loader::Quilt | Loader::NeoForge => {
            &["sodium", "lithium", "ferrite-core", "entityculling", "immediatelyfast", "modernfix", "dynamic-fps"]
        }
        Loader::Forge => &["embeddium", "ferrite-core", "entityculling", "immediatelyfast", "modernfix"],
        Loader::Vanilla => &[],
    }
}

/// Installs the proven performance mods that exist for this profile and aren't there yet.
pub async fn boost(ctx: &Ctx<'_>) -> Result<InstallResult> {
    let mut result = InstallResult::default();
    for slug in performance_mods(ctx.loader) {
        let Ok(meta) = project_meta(ctx, Source::Modrinth, slug).await else { continue };
        let already = mods::read_index(ctx.dir).contains_key(&mods::index_key(Source::Modrinth, &meta.id))
            || check_duplicate(ctx, Source::Modrinth, &meta.id, &meta.slug, &meta.title).await.is_some();
        if already {
            continue;
        }
        // Not every mod exists for every game version; those are simply skipped.
        if let Ok(installed) = install(ctx, Source::Modrinth, &meta.id, None, None).await {
            result.files.extend(installed.files);
        }
    }
    Ok(result)
}

// ---- Identifying files by hash ---------------------------------------------

/// What Modrinth knows about one file.
pub struct KnownFile {
    pub project: String,
    pub version: String,
    pub url: String,
    pub sha512: String,
}

/// Looks up files by sha1; unknown hashes are simply absent from the result.
pub async fn lookup_hashes(net: &Net, hashes: &[String]) -> Result<HashMap<String, KnownFile>> {
    let mut known = HashMap::new();
    for chunk in hashes.chunks(500) {
        let body = serde_json::json!({ "hashes": chunk, "algorithm": "sha1" });
        let res: HashMap<String, Value> = net.post_json(&format!("{MODRINTH}/version_files"), &body, None).await?;
        for (hash, version) in res {
            let file = version["files"].as_array().into_iter().flatten()
                .find(|f| f["hashes"]["sha1"].as_str() == Some(hash.as_str()));
            if let Some(file) = file {
                known.insert(hash.clone(), KnownFile {
                    project: text(&version, "project_id"),
                    version: text(&version, "id"),
                    url: text(file, "url"),
                    sha512: file["hashes"]["sha512"].as_str().unwrap_or("").to_string(),
                });
            }
        }
    }
    Ok(known)
}

/// Links files nobody told us about (dropped jars, modpack contents) to their Modrinth pages,
/// which gives them icons, details and update checks. Returns how many were recognised.
pub async fn identify(ctx: &Ctx<'_>) -> Result<usize> {
    use sha1::{Digest, Sha1};
    let (dir, kind) = (ctx.dir.to_path_buf(), ctx.kind);
    let unknown: Vec<(String, String)> = tokio::task::spawn_blocking(move || {
        mods::list(&dir, kind).into_iter()
            .filter(|m| m.source.is_none())
            .filter_map(|m| {
                let plain = m.file.strip_suffix(mods::DISABLED).unwrap_or(&m.file).to_string();
                let bytes = std::fs::read(dir.join(&m.file)).ok()?;
                Some((hex::encode(Sha1::digest(&bytes)), plain))
            })
            .collect()
    })
    .await?;
    if unknown.is_empty() {
        return Ok(0);
    }

    let hashes: Vec<String> = unknown.iter().map(|(h, _)| h.clone()).collect();
    let known = lookup_hashes(ctx.net, &hashes).await?;
    if known.is_empty() {
        return Ok(0);
    }

    let mut ids: Vec<String> = known.values().map(|k| k.project.clone()).collect();
    ids.sort();
    ids.dedup();
    let mut projects: HashMap<String, Value> = HashMap::new();
    for chunk in ids.chunks(200) {
        let list = urlencoding::encode(&serde_json::to_string(chunk)?).into_owned();
        let res: Vec<Value> = ctx.net.json(&format!("{MODRINTH}/projects?ids={list}")).await?;
        projects.extend(res.into_iter().map(|p| (text(&p, "id"), p)));
    }

    let mut index = mods::read_index(ctx.dir);
    let mut count = 0;
    for (hash, file) in &unknown {
        let Some(k) = known.get(hash) else { continue };
        let Some(p) = projects.get(&k.project) else { continue };
        index.insert(mods::index_key(Source::Modrinth, &k.project), Entry {
            source: Source::Modrinth,
            project: k.project.clone(),
            version: k.version.clone(),
            file: file.clone(),
            title: text(p, "title"),
            slug: text(p, "slug"),
            icon: text(p, "icon_url"),
        });
        count += 1;
    }
    mods::write_index(ctx.dir, &index)?;
    Ok(count)
}

/// Finds an installable project for a mod id seen in a dependency list or crash log.
pub async fn resolve_dependency(ctx: &Ctx<'_>, dep: &str) -> Option<Meta> {
    let slug = match dep {
        d if d == "fabric" || d.starts_with("fabric-") && d != "fabric-language-kotlin" => "fabric-api".to_string(),
        "cloth-config" | "cloth-config2" => "cloth-config".to_string(),
        "architectury" => "architectury-api".to_string(),
        "yet_another_config_lib_v3" | "yet_another_config_lib" => "yacl".to_string(),
        "kotlinforforge" => "kotlin-for-forge".to_string(),
        "puzzleslib" => "puzzles-lib".to_string(),
        "forgeconfigapiport" => "forge-config-api-port".to_string(),
        "owo" => "owo-lib".to_string(),
        other => other.replace('_', "-"),
    };
    let meta = project_meta(ctx, Source::Modrinth, &slug).await.ok()?;
    let files = versions(ctx, Source::Modrinth, &meta.id).await.ok()?;
    (!files.is_empty()).then_some(meta)
}

/// Raw CurseForge batch lookups, used by modpack installs.
pub async fn cf_batch(net: &Net, cf_key: &str, path: &str, field: &str, ids: &[u64]) -> Result<Vec<Value>> {
    if cf_key.is_empty() {
        bail!("CurseForge için Ayarlar'dan API anahtarı girmelisin");
    }
    let mut all = Vec::new();
    for chunk in ids.chunks(500) {
        let body = serde_json::json!({ field: chunk });
        let res: Value = net.post_json(&format!("{}{path}", cf_base()), &body, Some(("x-api-key", cf_key))).await?;
        all.extend(res["data"].as_array().cloned().unwrap_or_default());
    }
    Ok(all)
}

// ---- Updates ---------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub source: Source,
    pub project: String,
    pub file: String,
    pub title: String,
    pub version_id: String,
    pub version_name: String,
}

pub async fn updates(ctx: &Ctx<'_>) -> Vec<Update> {
    let entries: Vec<Entry> = mods::read_index(ctx.dir).into_values()
        .filter(|e| e.source != Source::CurseForge || !ctx.cf_key.is_empty())
        .collect();
    stream::iter(entries)
        .map(|entry| async move {
            let list = versions(ctx, entry.source, &entry.project).await.ok()?;
            let best = pick_best(&list)?;
            (best.id != entry.version && best.filename != entry.file).then(|| Update {
                source: entry.source,
                project: entry.project.clone(),
                file: entry.file.clone(),
                title: entry.title.clone(),
                version_id: best.id.clone(),
                version_name: best.name.clone(),
            })
        })
        .buffer_unordered(6)
        .filter_map(|u| async move { u })
        .collect()
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(source: Source, id: &str, slug: &str, title: &str) -> Hit {
        Hit {
            source, id: id.into(), slug: slug.into(), title: title.into(), description: String::new(),
            author: String::new(), icon: String::new(), downloads: 0, installed: false, duplicate_of: None, alt: None,
        }
    }

    #[test]
    fn sanitize_removes_everything_active() {
        let dirty = r#"<p onclick="x()">hi</p><script>alert(1)</script><img src="https://a.b/c.png" onerror="x()"><a href="javascript:x()">l</a><iframe src="https://evil"></iframe><style>*{}</style><img src="/rel.png">"#;
        let clean = sanitize(dirty);
        for bad in ["onclick", "<script", "alert(1)", "onerror", "javascript:", "<iframe", "<style", "/rel.png"] {
            assert!(!clean.contains(bad), "{bad} survived: {clean}");
        }
        assert!(clean.contains("https://a.b/c.png"));
        assert!(clean.contains(">hi<"));
    }

    #[test]
    fn markdown_with_embedded_html_is_sanitized() {
        let html = render_markdown("# T\n\n**b**\n\n<script>alert(1)</script>\n\n[l](https://a.b)");
        assert!(html.contains("<h1>T</h1>") && html.contains("<strong>b</strong>") && html.contains("https://a.b"));
        assert!(!html.contains("<script"));
    }

    #[test]
    fn same_project_on_both_sites_becomes_one_row() {
        let merged = merge_hits(
            vec![hit(Source::Modrinth, "m1", "sodium", "Sodium"), hit(Source::Modrinth, "m2", "lithium", "Lithium")],
            vec![hit(Source::CurseForge, "c1", "sodium", "Sodium"), hit(Source::CurseForge, "c2", "jade", "Jade")],
        );
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].alt.as_ref().unwrap().id, "c1");
        assert!(merged.iter().any(|h| h.id == "c2"));
    }

    #[test]
    fn download_hosts_are_restricted() {
        assert!(allowed_download(Source::CurseForge, "https://edge.forgecdn.net/files/1/2/a.jar"));
        assert!(allowed_download(Source::CurseForge, "https://mediafilez.forgecdn.net/files/1/2/a.jar"));
        assert!(!allowed_download(Source::CurseForge, "https://forgecdn.net.evil.com/a.jar"));
        assert!(!allowed_download(Source::CurseForge, "http://edge.forgecdn.net/a.jar"));
        assert!(allowed_download(Source::Modrinth, "https://cdn.modrinth.com/data/a.jar"));
        assert!(!allowed_download(Source::Modrinth, "https://example.com/a.jar"));
    }

    #[test]
    fn best_file_prefers_stable() {
        let v = |id: &str, channel: &str| FileVersion {
            id: id.into(), name: String::new(), channel: channel.into(), date: String::new(),
            game_versions: vec![], filename: String::new(), size: 0, url: None, sha1: None, deps: vec![],
        };
        assert_eq!(pick_best(&[v("a", "beta"), v("b", "release")]).unwrap().id, "b");
        assert_eq!(pick_best(&[v("a", "beta")]).unwrap().id, "a");
    }
}
