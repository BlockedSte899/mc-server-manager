//! Shared bounded network and decoded-media primitives. No Slint types or keys.
use super::files;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
/// Catalog transport and output ceilings. Source decoder limits remain stricter
/// than arbitrary full-size decoding (see files::decode_image).
pub const MAX_REMOTE_BYTES: u64 = 4 * 1024 * 1024;
pub const SCREENSHOT_EDGE: u32 = 1600;
pub const GALLERY_LIMIT: usize = 6;
#[derive(Clone, Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}
/// Bounded catalog raster, NOT an original-resolution viewer/decoder budget.
/// `edge` must be1..=1600; small images are never enlarged, larger ones retain
/// aspect ratio. Source pixels are admitted/decoded BEFORE downscaling: an
/// edge128 icon can require the same source allocation as an edge1600 gallery.
/// Call off UI and share the controller's heavy-memory admission, not merely
/// separate output-size semaphores. A thumbnail/fallback cannot recover details
/// already missing in the fetched source.
pub fn thumbnail(bytes: &[u8], name: &str, edge: u32) -> Result<Image, String> {
    if bytes.len() as u64 > MAX_REMOTE_BYTES {
        return Err("Catalog image exceeds size limit".into());
    }
    if edge == 0 || edge > SCREENSHOT_EDGE {
        return Err("Catalog image output exceeds size limit".into());
    }
    let svg =
        std::str::from_utf8(&bytes[..bytes.len().min(4096)]).is_ok_and(|s| s.contains("<svg"));
    let parsed = reqwest::Url::parse(name).ok();
    let path = parsed.as_ref().map_or(name, reqwest::Url::path);
    let decoded = files::decode_image(bytes, if svg { "image.svg" } else { path })?;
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
/// Catalog images only: fixed upstream CDNs, no credentials, ports, proxies or
/// redirects. Resolve once and pin only public addresses to prevent rebinding.
/// Artifact download policy remains separate; test seams supply synthetic bytes.
pub(crate) fn image_url(value: &str) -> Result<reqwest::Url, String> {
    if value.len() > 4096 {
        return Err("Catalog image URL exceeds limit".into());
    }
    let url = http_url(value)?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !matches!(
            url.host_str(),
            Some("cdn.modrinth.com" | "media.forgecdn.net" | "mediafilez.forgecdn.net")
        )
    {
        return Err("Untrusted catalog image destination".into());
    }
    Ok(url)
}
fn public_image_address(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => {
            let [a, b, _, _] = ip.octets();
            !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_unspecified()
                && !ip.is_broadcast()
                && !ip.is_multicast()
                && a != 0
                && a < 224
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 192 && b == 0)
                && !(a == 198 && (18..=19).contains(&b))
                && !ip.is_documentation()
        }
        std::net::IpAddr::V6(ip) => {
            let segments = ip.segments();
            segments[0] & 0xe000 == 0x2000 && !(segments[0] == 0x2001 && segments[1] == 0xdb8)
        }
    }
}
pub(crate) async fn image_bytes(value: &str) -> Result<Vec<u8>, String> {
    let url = image_url(value)?;
    let host = url.host_str().ok_or("Missing image host")?;
    let addresses = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::lookup_host((host, 443)),
    )
    .await
    .map_err(|_| "Image DNS timed out")?
    .map_err(|_| "Image DNS failed")?
    .collect::<Vec<_>>();
    if addresses.is_empty()
        || addresses.len() > 32
        || addresses.iter().any(|a| !public_image_address(a.ip()))
    {
        return Err("Image DNS did not return only public addresses".into());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, &addresses)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|_| "Cannot initialize image HTTP client")?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|_| "Image request failed")?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!("Image HTTP {}", response.status()));
    }
    bytes(response, MAX_REMOTE_BYTES).await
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
        let bytes = bytes(response(&url).await?, MAX_REMOTE_BYTES).await?;
        tokio::task::spawn_blocking(move || thumbnail(&bytes, &url, edge))
            .await
            .map_err(|e| e.to_string())?
    }
    .await
    .ok();
    cache.insert(key, result.clone());
    result
}

#[cfg(test)]
mod image_destination_tests {
    fn raster(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut bytes, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            // Alternating ONE-pixel details: a 512px preview cannot retain these.
            let pixels = (0..width * height)
                .flat_map(|i| {
                    if i % 2 == 0 {
                        [255, 0, 0, 255]
                    } else {
                        [0, 0, 255, 255]
                    }
                })
                .collect::<Vec<_>>();
            writer.write_image_data(&pixels).unwrap();
        }
        bytes
    }

    #[test]
    fn screenshot_retains_native_details_above_old_512px_preview() {
        let bytes = raster(1280, 720);
        let full = super::thumbnail(&bytes, "fixture.png", super::SCREENSHOT_EDGE).unwrap();
        assert_eq!((full.width, full.height), (1280, 720));
        assert_eq!(&full.rgba[..8], &[255, 0, 0, 255, 0, 0, 255, 255]);
        let small = super::thumbnail(&bytes, "fixture.png", 512).unwrap();
        assert_eq!(small.width, 512);
        assert!(small.height < full.height);
    }

    #[test]
    fn output_and_encoded_limits_do_not_relax_source_bomb_checks() {
        let bytes = raster(2000, 1);
        let decoded = super::thumbnail(&bytes, "fixture.png", super::SCREENSHOT_EDGE).unwrap();
        assert_eq!(decoded.width, super::SCREENSHOT_EDGE);
        assert!(decoded.rgba.len() <= (super::SCREENSHOT_EDGE as usize).pow(2) * 4);
        assert!(super::thumbnail(&bytes, "fixture.png", 0).is_err());
        assert!(super::thumbnail(&bytes, "fixture.png", super::SCREENSHOT_EDGE + 1).is_err());
        assert!(super::thumbnail(
            &vec![0; super::MAX_REMOTE_BYTES as usize + 1],
            "fixture.png",
            128
        )
        .is_err());
        for svg in [
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8193" height="1"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8192" height="8192"/>"#,
        ] {
            assert!(
                super::thumbnail(svg.as_bytes(), "fixture.svg", super::SCREENSHOT_EDGE).is_err()
            );
        }
    }

    #[test]
    fn decoded_cache_keeps_byte_budget_and_separates_quality_keys() {
        use std::sync::Arc;
        let cache = super::Cache::default();
        let pixels = Arc::new(vec![0; 1024 * 1024]);
        for i in 0..65 {
            cache.insert(
                format!("remote:1600:{i}"),
                Some(super::Image {
                    width: 512,
                    height: 512,
                    rgba: pixels.clone(),
                }),
            );
        }
        assert_eq!(cache.len(), 64);
        assert!(cache.get("remote:1600:0").is_none());
        assert!(cache.get("remote:1600:64").unwrap().is_some());
        assert!(cache.get("remote:512:64").is_none());
    }

    #[test]
    fn image_cdn_allowlist_and_public_address_policy_precede_io() {
        for host in [
            "cdn.modrinth.com",
            "media.forgecdn.net",
            "mediafilez.forgecdn.net",
        ] {
            assert!(super::image_url(&format!("https://{host}/image.png")).is_ok());
        }
        for value in [
            "http://cdn.modrinth.com/image",
            "https://user@cdn.modrinth.com/image",
            "https://cdn.modrinth.com.evil/image",
            "https://127.0.0.1/image",
            "https://cdn.modrinth.com:444/image",
            "file:///image",
        ] {
            assert!(super::image_url(value).is_err(), "{value}");
        }
        for value in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.1.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "198.18.0.1",
            "192.0.2.1",
            "224.0.0.1",
            "0.0.0.0",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "::ffff:127.0.0.1",
            "2001:db8::1",
        ] {
            assert!(
                !super::public_image_address(value.parse().unwrap()),
                "{value}"
            );
        }
        assert!(super::public_image_address("1.1.1.1".parse().unwrap()));
        assert!(super::public_image_address(
            "2606:4700::1111".parse().unwrap()
        ));
    }
}
