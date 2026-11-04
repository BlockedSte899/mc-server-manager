//! Shared bounded network and decoded-media primitives. No Slint types or keys.
use super::files;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
#[derive(Clone, Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}
pub fn thumbnail(bytes: &[u8], name: &str, edge: u32) -> Result<Image, String> {
    let svg =
        std::str::from_utf8(&bytes[..bytes.len().min(4096)]).is_ok_and(|s| s.contains("<svg"));
    let decoded = files::decode_image(bytes, if svg { "image.svg" } else { name })?;
    let raw = image::RgbaImage::from_raw(decoded.width, decoded.height, decoded.rgba)
        .ok_or("Invalid image buffer")?;
    let image = if raw.width() > edge || raw.height() > edge {
        image::DynamicImage::ImageRgba8(raw)
            .thumbnail(edge, edge)
            .into_rgba8()
    } else {
        raw
    };
    Ok(Image {
        width: image.width(),
        height: image.height(),
        rgba: Arc::new(image.into_raw()),
    })
}
pub fn http_url(url: &str) -> Result<reqwest::Url, String> {
    let u = reqwest::Url::parse(url).map_err(|_| "Invalid artifact/media URL")?;
    if !matches!(u.scheme(), "http" | "https")
        || !u.username().is_empty()
        || u.password().is_some()
        || u.host_str().is_none()
    {
        return Err("Only HTTP(S) artifact/media URLs without credentials are supported".into());
    }
    if u.scheme() == "http"
        && !u.host_str().is_some_and(|h| {
            h == "localhost"
                || h.parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        })
    {
        return Err(
            "Artifact/media URLs require HTTPS (HTTP is allowed only for loopback fixtures)".into(),
        );
    }
    Ok(u)
}
fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("mc-server-manager/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() >= 5
                || http_url(a.url().as_str()).is_err()
                || a.previous()
                    .last()
                    .is_some_and(|u| u.scheme() == "https" && a.url().scheme() != "https")
            {
                a.error("Unsafe redirect")
            } else {
                a.follow()
            }
        }))
        .build()
        .map_err(|_| "Cannot initialize HTTP client".into())
}
pub async fn response(url: &str) -> Result<reqwest::Response, String> {
    http_url(url)?;
    let r = client()?
        .get(url)
        .send()
        .await
        .map_err(|_| "Artifact/media HTTP request failed or timed out")?;
    if r.status() != reqwest::StatusCode::OK {
        return Err(format!("Artifact/media HTTP {}", r.status()));
    }
    Ok(r)
}
pub(crate) async fn bytes(mut r: reqwest::Response, cap: u64) -> Result<Vec<u8>, String> {
    if r.content_length().is_some_and(|n| n > cap) {
        return Err("HTTP response exceeds size limit".into());
    }
    let mut out = vec![];
    while let Some(chunk) = r.chunk().await.map_err(|_| "Incomplete HTTP response")? {
        if out.len() as u64 + chunk.len() as u64 > cap {
            return Err("HTTP response exceeds size limit".into());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
pub async fn fetch(url: &str, cap: u64) -> Result<tempfile::NamedTempFile, String> {
    use tokio::io::AsyncWriteExt;
    let mut r = response(url).await?;
    if r.content_length().is_some_and(|n| n > cap) {
        return Err("Download exceeds size limit".into());
    }
    let temp = tokio::task::spawn_blocking(tempfile::NamedTempFile::new)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let mut output = tokio::fs::OpenOptions::new()
        .write(true)
        .open(temp.path())
        .await
        .map_err(|e| e.to_string())?;
    let mut count = 0u64;
    while let Some(chunk) = r
        .chunk()
        .await
        .map_err(|_| "Incomplete artifact download")?
    {
        count = count
            .checked_add(chunk.len() as u64)
            .ok_or("Download size overflow")?;
        if count > cap {
            return Err("Download exceeds size limit".into());
        }
        output.write_all(&chunk).await.map_err(|e| e.to_string())?;
    }
    output.flush().await.map_err(|e| e.to_string())?;
    drop(output);
    Ok(temp)
}
#[derive(Default)]
pub struct Cache {
    entries: Mutex<VecDeque<(String, Option<Image>)>>,
}
impl Cache {
    pub fn get(&self, key: &str) -> Option<Option<Image>> {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }
    pub fn insert(&self, key: String, value: Option<Image>) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.retain(|(k, _)| k != &key);
        entries.push_back((key, value));
        while entries.len() > 256
            || entries
                .iter()
                .filter_map(|(_, v)| v.as_ref())
                .map(|i| i.rgba.len())
                .sum::<usize>()
                > 64 * 1024 * 1024
        {
            entries.pop_front();
        }
    }
    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn clear_failures(&self) {
        self.entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(_, v)| v.is_some());
    }
}
pub async fn remote(url: String, edge: u32, cache: Arc<Cache>) -> Option<Image> {
    let key = format!("{edge}:{url}");
    if let Some(hit) = cache.get(&key) {
        return hit;
    }
    let result = async {
        let bytes = bytes(response(&url).await?, 4 * 1024 * 1024).await?;
        tokio::task::spawn_blocking(move || thumbnail(&bytes, &url, edge))
            .await
            .map_err(|e| e.to_string())?
    }
    .await
    .ok();
    cache.insert(key, result.clone());
    result
}
