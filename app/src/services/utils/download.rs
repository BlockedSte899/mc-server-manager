use futures_util::StreamExt;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

use crate::services::events::EventSink;

#[derive(Debug, Clone, Serialize)]
pub struct DownloadProgress {
    pub key: String,
    pub received: u64,
    pub total: u64,
    pub percent: f64,
}

/// Downloads `url` to `dest`, reporting `download:progress` updates tagged
/// with `key` through the sink (when one is attached).
pub async fn download_file(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sink: Option<&dyn EventSink>,
    key: &str,
) -> Result<PathBuf, String> {
    download_cancellable(
        client,
        url,
        dest,
        sink,
        key,
        &std::sync::atomic::AtomicBool::new(false),
    )
    .await
}

/// Staged, bounded download. No URL/credential appears in an error. The
/// temporary file is owned by this future and disappears on cancellation.
pub async fn download_cancellable(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sink: Option<&dyn EventSink>,
    key: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<PathBuf, String> {
    download_limited(client, url, dest, sink, key, cancel, 1024 * 1024 * 1024).await
}
pub async fn download_limited(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    sink: Option<&dyn EventSink>,
    key: &str,
    cancel: &std::sync::atomic::AtomicBool,
    limit: u64,
) -> Result<PathBuf, String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| "Invalid download URL")?;
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("Invalid download URL".into());
    }
    let transfer = tokio::time::timeout(std::time::Duration::from_secs(600), async {
        crate::services::provision::check_cancel(cancel)?;
        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|_| "Download request failed or timed out")?;
        if resp.url().scheme() != parsed.scheme() {
            return Err("Download redirect changed protocol".into());
        }
        if !resp.status().is_success() {
            return Err(format!("Download HTTP {}", resp.status()));
        }
        let total = resp.content_length().unwrap_or(0);
        if total > limit {
            return Err("Download exceeds byte budget".into());
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let temporary =
            tempfile::NamedTempFile::new_in(dest.parent().unwrap_or_else(|| Path::new(".")))
                .map_err(|e| e.to_string())?;
        let mut file = tokio::fs::File::from_std(temporary.reopen().map_err(|e| e.to_string())?);
        let mut stream = resp.bytes_stream();
        let mut received: u64 = 0;
        let mut reported = std::time::Instant::now() - std::time::Duration::from_secs(1);
        while let Some(chunk) =
            tokio::time::timeout(std::time::Duration::from_secs(30), stream.next())
                .await
                .map_err(|_| "Download stream timed out")?
        {
            crate::services::provision::check_cancel(cancel)?;
            let chunk = chunk.map_err(|_| "Download stream failed")?;
            if received.saturating_add(chunk.len() as u64) > limit {
                return Err("Download exceeds byte budget".into());
            }
            received += chunk.len() as u64;
            file.write_all(&chunk).await.map_err(|e| e.to_string())?;
            let percent = if total > 0 {
                received as f64 / total as f64 * 100.0
            } else {
                0.0
            };
            if let Some(sink) = sink.filter(|_| {
                reported.elapsed() >= std::time::Duration::from_millis(100)
                    || (total > 0 && received == total)
            }) {
                sink.progress(key, received, total, percent);
                reported = std::time::Instant::now();
            }
        }
        file.flush().await.map_err(|e| e.to_string())?;
        file.sync_all().await.map_err(|e| e.to_string())?;
        if received == 0 || (total > 0 && total != received) {
            return Err("Download is empty or truncated".into());
        }
        crate::services::provision::check_cancel(cancel)?;
        drop(file);
        temporary.persist(dest).map_err(|e| e.to_string())?;
        if let Some(sink) = sink {
            sink.progress(key, received, total, if total > 0 { 100.0 } else { 0.0 });
        }
        Ok(dest.to_path_buf())
    });
    tokio::select! {
        result=transfer=>result.map_err(|_|"Download timed out".to_string())?,
        _=async{loop{if cancel.load(std::sync::atomic::Ordering::Acquire){break;}tokio::time::sleep(std::time::Duration::from_millis(100)).await;}}=>Err("Job cancelled".into())
    }
}

/// Percent-encodes a string for use in a query string.
pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Simple sha1 hex helper.
pub fn sha1_hex(data: &[u8]) -> String {
    use sha1::Digest;
    let mut hasher = sha1::Sha1::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

pub fn file_sha1(path: &Path) -> Result<String, String> {
    use sha1::Digest;
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = sha1::Sha1::new();
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// Extracts all <!-- <tag>..</tag> --> values from a maven-metadata.xml string.
pub fn extract_xml_tags(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after = &rest[start + open.len()..];
        if let Some(end) = after.find(&close) {
            out.push(after[..end].to_string());
            rest = &after[end..];
        } else {
            break;
        }
    }
    out
}
