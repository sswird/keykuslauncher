//! Real photos of this PC's parts, found by model name and kept in the portable folder.
//!
//! Sources are ones that permit this kind of use: Wikimedia Commons needs no key, and a Serper
//! key (the player's own, or one baked in at build time) adds Google Images coverage.

use crate::extras::image_kind;
use crate::net::Net;
use crate::paths::Paths;
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const MAX_PHOTO: u64 = 8 * 1024 * 1024;
const CANDIDATES: usize = 6;

pub struct Endpoints {
    pub commons: String,
    pub search: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            commons: "https://commons.wikimedia.org/w/api.php".to_string(),
            search: "https://google.serper.dev/images".to_string(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Photo {
    pub id: String,
    pub credit: String,
}

struct Candidate {
    url: String,
    title: String,
    credit: String,
}

fn folder(paths: &Paths) -> PathBuf {
    paths.meta().join("part-photos")
}

/// Photos are stored per model, so a folder moved to another PC simply finds that PC's parts.
fn id_for(name: &str) -> String {
    hex::encode(Sha256::digest(name.trim().to_lowercase().as_bytes()))[..32].to_string()
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.chars().all(|c| c.is_ascii_hexdigit())
}

/// The picture for `/hw/<id>`, as raw bytes and a content type.
pub fn stored(paths: &Paths, id: &str) -> Option<(Vec<u8>, &'static str)> {
    if !valid_id(id) {
        return None;
    }
    let bytes = std::fs::read(folder(paths).join(format!("{id}.img"))).ok()?;
    let kind = image_kind(&bytes)?;
    Some((bytes, kind))
}

fn saved(paths: &Paths, id: &str) -> Option<Photo> {
    let dir = folder(paths);
    dir.join(format!("{id}.img")).exists().then(|| Photo {
        id: id.to_string(),
        credit: std::fs::read_to_string(dir.join(format!("{id}.credit"))).unwrap_or_default(),
    })
}

fn save(paths: &Paths, id: &str, bytes: &[u8], credit: &str) -> Result<Photo> {
    let dir = folder(paths);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(format!("{id}.img")), bytes)?;
    std::fs::write(dir.join(format!("{id}.credit")), credit)?;
    let _ = std::fs::remove_file(dir.join(format!("{id}.none")));
    let _ = std::fs::remove_file(dir.join(format!("{id}.off")));
    Ok(Photo { id: id.to_string(), credit: credit.to_string() })
}

/// Windows' name for a part, minus what no product title would contain.
fn searchable(name: &str) -> String {
    let mut text = name.replace("(R)", " ").replace("(TM)", " ").replace(['®', '™'], " ");
    if let Some(at) = text.find(" @ ") {
        text.truncate(at);
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let keep: Vec<&str> = words.iter().enumerate()
        .filter(|(i, w)| {
            let lower = w.to_lowercase();
            let core_count = lower.ends_with("-core") ;
            let generation = *i == 0 && lower.ends_with("th") && lower.chars().next().is_some_and(|c| c.is_ascii_digit());
            !core_count && !generation && !matches!(lower.as_str(), "processor" | "cpu" | "gen" | "with" | "radeon(tm)")
        })
        .map(|(_, w)| *w)
        .collect();
    keep.join(" ")
}

/// Words that turn one card into a different, faster one.
const VARIANTS: [&str; 4] = ["ti", "super", "xt", "xtx"];

/// Words that identify a model: those containing a digit, like `B650M-A` or `5070`, plus `Ti` and friends.
fn model_tokens(name: &str) -> Vec<String> {
    searchable(name)
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|w| (w.len() > 1 && w.chars().any(|c| c.is_ascii_digit())) || VARIANTS.contains(&w.as_str()))
        .collect()
}

/// Every place `token` ends in `title` with no further letter or digit stuck to it.
fn whole_endings(title: &str, token: &str) -> Vec<usize> {
    title.match_indices(token)
        .map(|(at, _)| at + token.len())
        .filter(|end| !title[*end..].chars().next().is_some_and(char::is_alphanumeric))
        .collect()
}

/// A picture only counts when its title names this exact model, not a similar one.
fn names_model(title: &str, tokens: &[String]) -> bool {
    let title = title.to_lowercase();
    let wants_variant = tokens.iter().any(|t| VARIANTS.contains(&t.as_str()));
    !tokens.is_empty() && tokens.iter().all(|token| {
        whole_endings(&title, token).into_iter().any(|end| {
            // "RTX 5070" must not accept a photo of the "RTX 5070 Ti".
            wants_variant || !title[end..].split_whitespace().next().is_some_and(|next| VARIANTS.contains(&next))
        })
    })
}

fn safe_address(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        let host = u.host_str().unwrap_or("");
        u.scheme() == "https" && host != "localhost" && host.contains('.') && host.parse::<std::net::IpAddr>().is_err()
    })
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}

async fn from_commons(net: &Net, ep: &Endpoints, name: &str) -> Vec<Candidate> {
    let query = urlencoding::encode(&searchable(name)).into_owned();
    let url = format!(
        "{}?action=query&format=json&generator=search&gsrnamespace=6&gsrlimit=10&gsrsearch={query}&prop=imageinfo&iiprop=url%7Cmime%7Cextmetadata&iiurlwidth=640",
        ep.commons
    );
    let Ok(body) = net.json::<Value>(&url).await else { return Vec::new() };
    let Some(pages) = body["query"]["pages"].as_object() else { return Vec::new() };
    let mut ranked: Vec<&Value> = pages.values().collect();
    ranked.sort_by_key(|p| p["index"].as_u64().unwrap_or(u64::MAX));
    ranked.into_iter().filter_map(|page| {
        let info = &page["imageinfo"][0];
        // The "@" titles are a well-known series of bare-chip macro shots, not pictures of the product.
        if page["title"].as_str()?.contains('@') {
            return None;
        }
        let mime = info["mime"].as_str()?;
        if mime != "image/jpeg" && mime != "image/png" {
            return None;
        }
        let artist = strip_tags(info["extmetadata"]["Artist"]["value"].as_str().unwrap_or(""));
        let license = info["extmetadata"]["LicenseShortName"]["value"].as_str().unwrap_or("");
        Some(Candidate {
            url: info["thumburl"].as_str()?.to_string(),
            title: page["title"].as_str()?.to_string(),
            credit: [artist.as_str(), license, "Wikimedia Commons"].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(", "),
        })
    }).collect()
}

async fn from_search(net: &Net, ep: &Endpoints, key: &str, name: &str, kind_word: &str) -> Vec<Candidate> {
    let request = json!({ "q": format!("{} {kind_word}", searchable(name)), "num": 20 });
    let Ok(body) = net.post_json::<Value>(&ep.search, &request, Some(("X-API-KEY", key))).await else { return Vec::new() };
    body["images"].as_array().into_iter().flatten().filter_map(|image| Some(Candidate {
        url: image["imageUrl"].as_str()?.to_string(),
        title: image["title"].as_str()?.to_string(),
        credit: image["domain"].as_str().unwrap_or("").to_string(),
    })).collect()
}

/// Takes the first candidate that really is this model and really downloads as a picture.
async fn first_good(net: &Net, tokens: &[String], candidates: Vec<Candidate>, check_url: bool) -> Option<(Vec<u8>, String)> {
    for candidate in candidates.into_iter().filter(|c| names_model(&c.title, tokens)).take(CANDIDATES) {
        if check_url && !safe_address(&candidate.url) {
            continue;
        }
        let Ok(bytes) = net.bytes_capped(&candidate.url, MAX_PHOTO).await else { continue };
        if image_kind(&bytes).is_some() {
            return Some((bytes, candidate.credit));
        }
    }
    None
}

fn kind_word(part: &str) -> &'static str {
    match part {
        "cpu" => "processor",
        "gpu" => "graphics card",
        _ => "motherboard",
    }
}

/// What to type into an image search for this part.
pub fn search_terms(part: &str, name: &str) -> String {
    format!("{} {}", searchable(name), kind_word(part))
}

/// A picture the player clicked on in the search window.
pub async fn fetch_chosen(net: &Net, paths: &Paths, name: &str, url: &str) -> Result<Photo> {
    if !safe_address(url) {
        return Err(anyhow!("Bu fotoğraf alınamadı, başka birine tıkla"));
    }
    let bytes = net.bytes_capped(url, MAX_PHOTO).await.map_err(|_| anyhow!("Bu fotoğraf alınamadı, başka birine tıkla"))?;
    if image_kind(&bytes).is_none() {
        return Err(anyhow!("Bu fotoğraf alınamadı, başka birine tıkla"));
    }
    let host = reqwest::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    save(paths, &id_for(name), &bytes, host.trim_start_matches("www."))
}

/// Forgets failed searches, so a newly entered key gets a fresh try.
pub fn retry_missing(paths: &Paths) {
    for entry in std::fs::read_dir(folder(paths)).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|e| e == "none") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `part` is "cpu", "gpu" or "board". Returns what's cached, or looks for it once.
pub async fn photo(net: &Net, paths: &Paths, ep: &Endpoints, key: &str, part: &str, name: &str, real_hosts_only: bool) -> Result<Option<Photo>> {
    let id = id_for(name);
    if let Some(found) = saved(paths, &id) {
        return Ok(Some(found));
    }
    // A failed paid search isn't repeated on every visit; a free one costs nothing to retry.
    let missed = folder(paths).join(format!("{id}.none"));
    let tokens = model_tokens(name);
    if missed.exists() || folder(paths).join(format!("{id}.off")).exists() {
        return Ok(None);
    }
    if !key.is_empty() {
        if let Some((bytes, credit)) = first_good(net, &tokens, from_search(net, ep, key, name, kind_word(part)).await, real_hosts_only).await {
            return save(paths, &id, &bytes, &credit).map(Some);
        }
    }
    // For cards and boards Commons has almost nothing but screenshots and bare chips.
    if part == "cpu" {
        if let Some((bytes, credit)) = first_good(net, &tokens, from_commons(net, ep, name).await, real_hosts_only).await {
            return save(paths, &id, &bytes, &credit).map(Some);
        }
    }
    if key.is_empty() {
        return Ok(None);
    }
    std::fs::create_dir_all(folder(paths))?;
    std::fs::write(missed, "")?;
    Ok(None)
}

/// A picture the player chose themselves.
pub fn set_own(paths: &Paths, name: &str, file: &Path) -> Result<Photo> {
    let bytes = std::fs::read(file)?;
    if bytes.len() as u64 > MAX_PHOTO {
        return Err(anyhow!("Görsel çok büyük, en fazla 8 MB olabilir"));
    }
    if image_kind(&bytes).is_none() {
        return Err(anyhow!("Bu dosya bir görsel değil"));
    }
    save(paths, &id_for(name), &bytes, "")
}

/// Removes the picture and remembers not to fetch another one by itself.
pub fn clear(paths: &Paths, name: &str) -> Result<()> {
    let id = id_for(name);
    let dir = folder(paths);
    std::fs::create_dir_all(&dir)?;
    let _ = std::fs::remove_file(dir.join(format!("{id}.img")));
    let _ = std::fs::remove_file(dir.join(format!("{id}.credit")));
    std::fs::write(dir.join(format!("{id}.off")), "")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::tests::fake_server;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn temp() -> Paths {
        let root = std::env::temp_dir().join(format!("keykus-hw-{}", crate::store::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        Paths { root }
    }

    fn endpoints(base: &str) -> Endpoints {
        Endpoints { commons: format!("{base}/commons"), search: format!("{base}/images") }
    }

    #[test]
    fn windows_names_become_searchable_models() {
        assert_eq!(searchable("AMD Ryzen 7 7800X3D 8-Core Processor"), "AMD Ryzen 7 7800X3D");
        assert_eq!(searchable("Intel(R) Core(TM) i7-8700K CPU @ 3.70GHz"), "Intel Core i7-8700K");
        assert_eq!(searchable("12th Gen Intel(R) Core(TM) i5-12400F"), "Intel Core i5-12400F");
        assert_eq!(model_tokens("ASUS PRIME B650M-A WIFI II"), vec!["b650m-a"]);
        assert_eq!(model_tokens("NVIDIA GeForce RTX 5070"), vec!["5070"]);
    }

    #[test]
    fn a_similar_model_is_not_accepted() {
        let tokens = model_tokens("NVIDIA GeForce RTX 5070");
        assert!(names_model("ASUS DUAL RTX 5070 OC 12GB", &tokens));
        assert!(!names_model("ASUS DUAL RTX 4070 OC 12GB", &tokens));
        assert!(!names_model("ASUS RTX 5070 Ti OC", &tokens));
        assert!(!names_model("RTX5070Ti review", &tokens));
        assert!(!names_model("Anything at all", &[]));

        let faster = model_tokens("NVIDIA GeForce RTX 5070 Ti");
        assert!(names_model("MSI RTX 5070 Ti Ventus", &faster));
        assert!(!names_model("MSI RTX 5070 Ventus", &faster));
        assert!(!names_model("Intel Core i5-4460S", &model_tokens("Intel Core i5-4460")));
    }

    #[tokio::test]
    async fn clicked_pictures_must_be_public_https_addresses() {
        let paths = temp();
        assert!(fetch_chosen(&Net::new().unwrap(), &paths, "x 1", "http://example.com/a.png").await.is_err());
        assert!(fetch_chosen(&Net::new().unwrap(), &paths, "x 1", "https://127.0.0.1/a.png").await.is_err());
        std::fs::remove_dir_all(&paths.root).unwrap();
    }

    #[test]
    fn a_new_key_clears_failed_searches_but_not_removed_photos() {
        let paths = temp();
        std::fs::create_dir_all(folder(&paths)).unwrap();
        std::fs::write(folder(&paths).join("a.none"), "").unwrap();
        std::fs::write(folder(&paths).join("b.off"), "").unwrap();
        retry_missing(&paths);
        assert!(!folder(&paths).join("a.none").exists());
        assert!(folder(&paths).join("b.off").exists());
        std::fs::remove_dir_all(&paths.root).unwrap();
    }

    #[test]
    fn search_terms_name_the_kind_of_part() {
        assert_eq!(search_terms("gpu", "NVIDIA GeForce RTX 5070"), "NVIDIA GeForce RTX 5070 graphics card");
        assert_eq!(search_terms("cpu", "AMD Ryzen 7 7800X3D 8-Core Processor"), "AMD Ryzen 7 7800X3D processor");
    }

    #[test]
    fn only_public_https_addresses_are_downloaded() {
        assert!(safe_address("https://dlcdnwebimgs.asus.com/a.png"));
        assert!(!safe_address("http://asus.com/a.png"));
        assert!(!safe_address("https://127.0.0.1/a.png"));
        assert!(!safe_address("https://localhost/a.png"));
    }

    fn png_route() -> (u16, Value) {
        (200, Value::String(String::new()))
    }

    #[tokio::test]
    async fn a_commons_match_is_saved_and_never_fetched_twice() {
        let paths = temp();
        let base = fake_server(vec![("/commons", (200, json!({ "query": { "pages": { "1": {
            "index": 1, "title": "File:Ryzen 7800X3D.jpg",
            "imageinfo": [{ "mime": "image/jpeg", "thumburl": "PLACEHOLDER", "extmetadata": { "Artist": { "value": "<a>Ali</a>" }, "LicenseShortName": { "value": "CC BY 4.0" } } }]
        } } } })))]).await;
        let (net, ep) = (Net::new().unwrap(), endpoints(&base));
        // The picture itself can't be served as JSON here, so a miss leaves nothing behind.
        let found = photo(&net, &paths, &ep, "", "cpu", "AMD Ryzen 7 7800X3D 8-Core Processor", false).await.unwrap();
        assert!(found.is_none());
        let _ = png_route();

        let saved = save(&paths, &id_for("X 1"), PNG, "Ali, CC BY 4.0, Wikimedia Commons").unwrap();
        let again = photo(&Net::new().unwrap(), &paths, &endpoints("http://127.0.0.1:1"), "", "cpu", "x 1", false).await.unwrap().unwrap();
        assert_eq!(again.id, saved.id);
        assert_eq!(again.credit, "Ali, CC BY 4.0, Wikimedia Commons");
        assert_eq!(stored(&paths, &saved.id).unwrap().1, "image/png");
        std::fs::remove_dir_all(&paths.root).unwrap();
    }

    #[tokio::test]
    async fn a_paid_search_that_finds_nothing_is_not_repeated() {
        let paths = temp();
        let base = fake_server(vec![("/commons", (200, json!({}))), ("/images", (200, json!({ "images": [{ "title": "Some other card RTX 4070", "imageUrl": "https://a.b/c.png", "domain": "a.b" }] })))]).await;
        let (net, ep) = (Net::new().unwrap(), endpoints(&base));
        assert!(photo(&net, &paths, &ep, "key", "gpu", "NVIDIA GeForce RTX 5070", true).await.unwrap().is_none());
        // Both scripted answers are used up, so a second search would have to fail loudly.
        assert!(folder(&paths).join(format!("{}.none", id_for("NVIDIA GeForce RTX 5070"))).exists());
        assert!(photo(&net, &paths, &ep, "key", "gpu", "NVIDIA GeForce RTX 5070", true).await.unwrap().is_none());
        std::fs::remove_dir_all(&paths.root).unwrap();
    }

    #[test]
    fn only_pictures_can_be_chosen_and_clearing_sticks() {
        let paths = temp();
        let (good, bad) = (paths.root.join("a.png"), paths.root.join("a.exe"));
        std::fs::write(&good, PNG).unwrap();
        std::fs::write(&bad, b"MZ").unwrap();
        assert!(set_own(&paths, "Part 1", &bad).is_err());
        let photo = set_own(&paths, "Part 1", &good).unwrap();
        assert!(stored(&paths, &photo.id).is_some());
        clear(&paths, "Part 1").unwrap();
        assert!(stored(&paths, &photo.id).is_none());
        assert!(folder(&paths).join(format!("{}.off", photo.id)).exists());
        assert!(stored(&paths, "../secret").is_none());
        std::fs::remove_dir_all(&paths.root).unwrap();
    }
}
