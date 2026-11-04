pub mod bukkit;
pub mod curseforge;
pub mod fabric;
pub mod forge;
pub mod modrinth;
pub mod paper;
pub mod purpur;
pub mod vanilla;

/// Bounded text for Maven/catalog endpoints, with no response body or URL in
/// errors. Unlike Response::text this never buffers an unbounded response.
pub async fn bounded_text(mut response: reqwest::Response) -> Result<String, String> {
    const CAP: usize = 8 * 1024 * 1024;
    if !response.status().is_success() {
        return Err(format!("Catalog HTTP {}", response.status()));
    }
    if response.content_length().is_some_and(|n| n > CAP as u64) {
        return Err("Catalog exceeds 8 MiB limit".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Catalog stream failed")?
    {
        if bytes.len().saturating_add(chunk.len()) > CAP {
            return Err("Catalog exceeds 8 MiB limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| "Catalog is not valid UTF-8".into())
}
pub async fn bounded_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, String> {
    serde_json::from_str(&bounded_text(response).await?)
        .map_err(|_| "Invalid catalog response".into())
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("mc-server-manager/0.1.0")
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(180))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5
                || !attempt.url().username().is_empty()
                || attempt.url().password().is_some()
                || attempt
                    .previous()
                    .last()
                    .is_some_and(|old| old.scheme() == "https" && attempt.url().scheme() != "https")
            {
                attempt.error("Unsafe or excessive redirect")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .unwrap_or_default()
}
