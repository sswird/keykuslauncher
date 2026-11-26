//! HTTP client and the verified, concurrent download queue.

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{stream, StreamExt, TryStreamExt};
use serde::{de::DeserializeOwned, Serialize};
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub stage: String,
    pub done: u64,
    pub total: u64,
    /// Bytes per second averaged over the download so far.
    pub speed: u64,
}

pub type Report = Arc<dyn Fn(Progress) + Send + Sync>;

pub fn stage(report: &Report, name: &str) {
    report(Progress { stage: name.to_string(), done: 0, total: 0, speed: 0 });
}

#[derive(Clone, Debug)]
pub struct Download {
    pub url: String,
    pub path: PathBuf,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

impl Download {
    /// Size is enough when known; hashing every asset on each launch would be slow.
    /// `strict` hashes anyway, which is what "repair" is for.
    async fn is_present(&self, strict: bool) -> bool {
        let Ok(meta) = tokio::fs::metadata(&self.path).await else {
            return false;
        };
        if let (Some(size), false) = (self.size, strict && self.sha1.is_some()) {
            return meta.len() == size;
        }
        match &self.sha1 {
            Some(expected) => hash_file(&self.path).await.is_ok_and(|h| &h == expected),
            None => true,
        }
    }
}

async fn hash_file(path: &Path) -> Result<String> {
    let bytes = tokio::fs::read(path).await?;
    let digest = tokio::task::spawn_blocking(move || Sha1::digest(&bytes)).await?;
    Ok(hex::encode(digest))
}

#[derive(Clone)]
pub struct Net {
    client: reqwest::Client,
    downloads: usize,
}

const DEFAULT_DOWNLOADS: usize = 64;

/// Only HTTP proxies work with this client; anything else means a direct connection.
fn usable_proxy(address: &str) -> Option<reqwest::Proxy> {
    let address = address.trim();
    if !(address.starts_with("http://") || address.starts_with("https://")) {
        return None;
    }
    reqwest::Proxy::all(address).ok()
}

impl Net {
    pub fn new() -> Result<Self> {
        Self::configured("", 0)
    }

    pub fn configured(proxy: &str, downloads: u32) -> Result<Self> {
        let mut builder = reqwest::Client::builder()
            .user_agent(concat!("keykus-launcher/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(45));
        if let Some(proxy) = usable_proxy(proxy) {
            builder = builder.proxy(proxy);
        }
        let downloads = if downloads == 0 { DEFAULT_DOWNLOADS } else { downloads as usize };
        Ok(Self { client: builder.build()?, downloads })
    }

    pub async fn json<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        let res = self.client.get(url).send().await
            .with_context(|| format!("bağlantı kurulamadı: {url}"))?
            .error_for_status()?;
        Ok(res.json().await?)
    }

    pub async fn json_keyed<T: DeserializeOwned>(&self, url: &str, header: &str, key: &str) -> Result<T> {
        let res = self.client.get(url).header(header, key).send().await
            .with_context(|| format!("bağlantı kurulamadı: {url}"))?
            .error_for_status()?;
        Ok(res.json().await?)
    }

    pub async fn post_json<T: DeserializeOwned>(&self, url: &str, body: &serde_json::Value, key: Option<(&str, &str)>) -> Result<T> {
        let mut req = self.client.post(url).json(body);
        if let Some((header, value)) = key {
            req = req.header(header, value);
        }
        let res = req.send().await
            .with_context(|| format!("bağlantı kurulamadı: {url}"))?
            .error_for_status()?;
        Ok(res.json().await?)
    }

    pub async fn post_form<T: DeserializeOwned>(&self, url: &str, form: &[(&str, &str)]) -> Result<T> {
        let res = self.client.post(url).form(form).send().await
            .with_context(|| format!("bağlantı kurulamadı: {url}"))?
            .error_for_status()?;
        Ok(res.json().await?)
    }

    /// For services that explain failures in the body of an error response.
    async fn status_and_json(res: reqwest::Response) -> Result<(u16, serde_json::Value)> {
        let status = res.status().as_u16();
        let body = res.bytes().await?;
        Ok((status, serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null)))
    }

    pub async fn post_form_status(&self, url: &str, form: &[(&str, &str)]) -> Result<(u16, serde_json::Value)> {
        let res = self.client.post(url).form(form).send().await.with_context(|| format!("bağlantı kurulamadı: {url}"))?;
        Self::status_and_json(res).await
    }

    pub async fn post_json_status(&self, url: &str, body: &serde_json::Value) -> Result<(u16, serde_json::Value)> {
        let res = self.client.post(url).header("accept", "application/json").json(body).send().await
            .with_context(|| format!("bağlantı kurulamadı: {url}"))?;
        Self::status_and_json(res).await
    }

    pub async fn get_bearer_status(&self, url: &str, token: &str) -> Result<(u16, serde_json::Value)> {
        let res = self.client.get(url).bearer_auth(token).send().await.with_context(|| format!("bağlantı kurulamadı: {url}"))?;
        Self::status_and_json(res).await
    }

    /// For files from hosts we don't control: refuses anything that says it's over `max` bytes.
    pub async fn bytes_capped(&self, url: &str, max: u64) -> Result<Vec<u8>> {
        let res = self.client.get(url).send().await
            .with_context(|| format!("bağlantı kurulamadı: {url}"))?
            .error_for_status()?;
        if res.content_length().is_some_and(|n| n > max) {
            bail!("dosya çok büyük");
        }
        let bytes = res.bytes().await?;
        if bytes.len() as u64 > max {
            bail!("dosya çok büyük");
        }
        Ok(bytes.to_vec())
    }

    pub async fn bytes(&self, url: &str) -> Result<Vec<u8>> {
        let res = self.client.get(url).send().await
            .with_context(|| format!("bağlantı kurulamadı: {url}"))?
            .error_for_status()?;
        Ok(res.bytes().await?.to_vec())
    }

    pub async fn fetch(&self, d: &Download) -> Result<()> {
        if d.is_present(false).await {
            return Ok(());
        }
        self.fetch_retry(d, &|_| {}, &|_| {}).await
    }

    async fn fetch_retry(
        &self,
        d: &Download,
        add: &(dyn Fn(u64) + Send + Sync),
        sub: &(dyn Fn(u64) + Send + Sync),
    ) -> Result<()> {
        let mut last = anyhow!("indirme başlamadı");
        for attempt in 0..4u64 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(500 * attempt)).await;
            }
            let counted = AtomicU64::new(0);
            let track = |n: u64| {
                counted.fetch_add(n, Ordering::Relaxed);
                add(n);
            };
            match self.fetch_once(d, &track).await {
                Ok(()) => return Ok(()),
                Err(e) => {
                    sub(counted.load(Ordering::Relaxed));
                    last = e;
                }
            }
        }
        Err(last.context(format!("indirilemedi: {}", d.url)))
    }

    async fn fetch_once(&self, d: &Download, on_bytes: &(dyn Fn(u64) + Send + Sync)) -> Result<()> {
        if let Some(parent) = d.path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        // Its own name per download: a server install and a game launch may fetch the same file at once.
        let mut tmp = d.path.clone().into_os_string();
        tmp.push(format!(".{:08x}.part", rand::random::<u32>()));
        let tmp = PathBuf::from(tmp);
        let result = self.fetch_into(d, &tmp, on_bytes).await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&tmp).await;
        }
        result
    }

    async fn fetch_into(&self, d: &Download, tmp: &Path, on_bytes: &(dyn Fn(u64) + Send + Sync)) -> Result<()> {
        let mut res = self.client.get(&d.url).send().await?.error_for_status()?;
        let mut file = tokio::fs::File::create(tmp).await?;
        let mut hasher = Sha1::new();
        while let Some(chunk) = res.chunk().await? {
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
            on_bytes(chunk.len() as u64);
        }
        file.flush().await?;
        drop(file);

        if let Some(expected) = &d.sha1 {
            let actual = hex::encode(hasher.finalize());
            if &actual != expected {
                bail!("sha1 uyuşmadı: {}", d.url);
            }
        }
        tokio::fs::rename(tmp, &d.path).await?;
        Ok(())
    }

    pub async fn download_all(&self, mut items: Vec<Download>, report: &Report, strict: bool) -> Result<()> {
        let mut seen = HashSet::new();
        items.retain(|d| seen.insert(d.path.clone()));

        stage(report, if strict { "Dosyalar onarılıyor" } else { "Dosyalar kontrol ediliyor" });
        let missing: Vec<Download> = stream::iter(items)
            .map(|d| async move { (!d.is_present(strict).await).then_some(d) })
            .buffer_unordered(if strict { self.downloads.min(16) } else { self.downloads })
            .filter_map(|d| async move { d })
            .collect()
            .await;
        if missing.is_empty() {
            return Ok(());
        }

        let total: u64 = missing.iter().filter_map(|d| d.size).sum();
        let done = Arc::new(AtomicU64::new(0));
        let started = Instant::now();
        let last_emit = Arc::new(AtomicU64::new(0));

        stream::iter(missing.into_iter().map(Ok::<_, anyhow::Error>))
            .try_for_each_concurrent(32, |d| {
                let done_add = done.clone();
                let done_sub = done.clone();
                let last_emit = last_emit.clone();
                let report = report.clone();
                async move {
                    let add = move |n: u64| {
                        let now = done_add.fetch_add(n, Ordering::Relaxed) + n;
                        let ms = started.elapsed().as_millis() as u64;
                        let prev = last_emit.load(Ordering::Relaxed);
                        if ms.saturating_sub(prev) >= 120
                            && last_emit
                                .compare_exchange(prev, ms, Ordering::Relaxed, Ordering::Relaxed)
                                .is_ok()
                        {
                            report(Progress {
                                stage: "İndiriliyor".to_string(),
                                done: now,
                                total: total.max(now),
                                speed: now * 1000 / ms.max(1),
                            });
                        }
                    };
                    let sub = move |n: u64| {
                        done_sub.fetch_sub(n, Ordering::Relaxed);
                    };
                    self.fetch_retry(&d, &add, &sub).await
                }
            })
            .await
    }
}
