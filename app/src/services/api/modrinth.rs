use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("mc-server-manager/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() >= 5
                || a.url().scheme() != "https"
                || !a.url().username().is_empty()
                || a.url().password().is_some()
            {
                a.error("Unsafe Modrinth redirect")
            } else {
                a.follow()
            }
        }))
        .build()
        .map_err(|_| "Cannot initialize Modrinth HTTP client".into())
}
use crate::services::utils::download::urlencode;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GalleryItem {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub featured: bool,
}

/// Search hits carry `gallery` as a plain array of URL strings, the full
/// project schema (bulk endpoint) uses objects — accept both.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GalleryEntry {
    Full(GalleryItem),
    Url(String),
}

impl GalleryEntry {
    pub fn url(&self) -> &str {
        match self {
            GalleryEntry::Full(g) => &g.url,
            GalleryEntry::Url(u) => u,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModrinthProject {
    /// Search hits call it "project_id", the full project schema (bulk
    /// endpoint) calls it "id" — accept both.
    #[serde(default, alias = "id")]
    pub project_id: String,
    #[serde(default)]
    pub slug: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub project_type: String,
    #[serde(default)]
    pub downloads: i64,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub server_side: Option<String>,
    #[serde(default)]
    pub client_side: Option<String>,
    #[serde(default, alias = "versions")]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    /// Search hits don't include it (bulk does); search returns URL strings,
    /// bulk returns objects.
    #[serde(default)]
    pub gallery: Vec<GalleryEntry>,
}

/// Fetches full project records (incl. `gallery`) for the given ids in one call.
pub async fn projects_bulk(ids: &[String]) -> Result<Vec<ModrinthProject>, String> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    if ids.len() > 100 {
        return Err("Too many Modrinth project IDs".into());
    }
    let ids_json = serde_json::to_string(ids).map_err(|e| e.to_string())?;
    // The JSON array must be percent-encoded — raw [ ] " , in a query string
    // break the request.
    let url = format!(
        "https://api.modrinth.com/v2/projects?ids={}",
        crate::services::utils::download::urlencode(&ids_json)
    );
    let resp = client()?
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Modrinth API error: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Modrinth API {}", resp.status()));
    }
    bounded_json(resp).await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionFile {
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub hashes: HashMap<String, String>,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub env: Option<FileEnv>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileEnv {
    #[serde(default)]
    pub client: Option<String>,
    #[serde(default)]
    pub server: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModrinthVersion {
    #[serde(default)]
    pub environment: String,
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version_number: String,
    #[serde(default)]
    pub date_published: String,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    #[serde(default)]
    pub files: Vec<VersionFile>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dependency {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub dependency_type: Option<String>,
    #[serde(default)]
    pub version_id: Option<String>,
}

#[derive(Deserialize)]
struct SearchResp {
    #[serde(default)]
    hits: Vec<ModrinthProject>,
}

pub async fn search(
    query: &str,
    project_type: &str,
    loaders: &[String],
    game_version: Option<&str>,
    limit: i64,
) -> Result<Vec<ModrinthProject>, String> {
    let url = search_url(query, project_type, loaders, game_version, limit)?;
    let resp = client()?
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Modrinth search: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Modrinth search {}", resp.status()));
    }
    let data: SearchResp = bounded_json(resp).await?;
    Ok(data.hits)
}
pub fn search_url(
    query: &str,
    project_type: &str,
    loaders: &[String],
    game_version: Option<&str>,
    limit: i64,
) -> Result<String, String> {
    let mut facets: Vec<Vec<String>> = Vec::new();
    if !project_type.is_empty() {
        facets.push(vec![format!("project_type:{project_type}")]);
    }
    if let Some(loader) = loaders.first() {
        facets.push(vec![format!("loaders:{loader}")]);
    }
    if let Some(gv) = game_version.filter(|s| !s.trim().is_empty() && *s != ".*") {
        facets.push(vec![format!("versions:{gv}")]);
    }
    let facets_json = serde_json::to_string(&facets).map_err(|e| e.to_string())?;
    Ok(format!(
        "https://api.modrinth.com/v2/search?query={}&limit={}&facets={}",
        urlencode(query),
        limit.clamp(1, 100),
        urlencode(&facets_json)
    ))
}
pub(crate) async fn bounded_json<T: serde::de::DeserializeOwned>(
    mut response: reqwest::Response,
) -> Result<T, String> {
    const CAP: usize = 8 * 1024 * 1024;
    if response.content_length().is_some_and(|n| n > CAP as u64) {
        return Err("Modrinth response exceeds 8 MiB limit".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len().checked_add(chunk.len()).is_none_or(|n| n > CAP) {
            return Err("Modrinth response exceeds 8 MiB limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

pub async fn project_versions(
    project_id: &str,
    game_version: Option<&str>,
    loader: Option<&str>,
) -> Result<Vec<ModrinthVersion>, String> {
    let url = format!(
        "https://api.modrinth.com/v2/project/{}/version",
        urlencode(project_id)
    );
    let resp = client()?
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("Modrinth versions: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Modrinth versions {}", resp.status()));
    }
    let mut versions: Vec<ModrinthVersion> = bounded_json(resp).await?;
    let game_version = game_version.filter(|s| !s.trim().is_empty() && *s != ".*");
    versions.retain(|v| {
        let ok_game = game_version
            .map(|g| v.game_versions.iter().any(|x| x == g))
            .unwrap_or(true);
        let ok_loader = loader
            .map(|l| v.loaders.iter().any(|x| x == l))
            .unwrap_or(true);
        ok_game && ok_loader
    });
    versions.sort_by(|a, b| b.date_published.cmp(&a.date_published));
    Ok(versions)
}

/// Fetches a remote icon via the native HTTP client (bypassing the webview's
/// image network) and returns it as a `data:image/...;base64,...` URL.
pub async fn icon_data_url(url: &str) -> Result<Option<String>, String> {
    if !url.starts_with("https://") {
        return Ok(None);
    }
    let resp = client()?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Modrinth icon: {e}"))?;
    if !resp.status().is_success() {
        return Ok(None);
    }
    let ctype = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/png")
        .to_string();
    let bytes = crate::services::server::mods::media::bytes(resp, 5_000_000).await?;
    if bytes.is_empty() || bytes.len() > 5_000_000 {
        return Ok(None);
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(Some(format!("data:{ctype};base64,{b64}")))
}

/// Maps a server core to the modrinth loader + project type for filtering.
pub fn loader_for_core(core: &str) -> (&'static str, &'static str) {
    let c = crate::services::server::mods::capability(core);
    (c.loader, c.project_type)
}

/// Exact installed-byte identity. Never searches by an ambiguous filename.
/// API v2 contract verified against /websites/modrinth_api (2026-11-02).
pub async fn version_file_update(
    hash: &str,
    mc: &str,
    loader: &str,
) -> Result<ModrinthVersion, String> {
    version_file_update_at(&client()?, "https://api.modrinth.com/v2", hash, mc, loader).await
}
pub(crate) async fn version_file_update_at(
    client: &reqwest::Client,
    base: &str,
    hash: &str,
    mc: &str,
    loader: &str,
) -> Result<ModrinthVersion, String> {
    if !crate::services::server::mods::valid_sha1(hash) {
        return Err("Invalid installed SHA1".into());
    }
    let game_versions: Vec<&str> = crate::services::server::worlds::game_version_filter(mc)
        .into_iter()
        .collect();
    let r = client
        .post(format!("{base}/version_file/{hash}/update?algorithm=sha1"))
        .json(&serde_json::json!({"loaders":[loader],"game_versions":game_versions}))
        .send()
        .await
        .map_err(|_| "Modrinth hash update request failed")?;
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("Installed file is unknown to Modrinth; old file was not changed".into());
    }
    if !r.status().is_success() {
        return Err(format!("Modrinth hash update {}", r.status()));
    }
    bounded_json(r).await
}
