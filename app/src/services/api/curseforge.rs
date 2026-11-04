use serde::{Deserialize, Serialize};

fn client() -> Result<reqwest::Client, CfError> {
    // Never forward the credential header through ANY redirect, even same-host.
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(45))
        .build()
        .map_err(|_| CfError::Api("Cannot initialize CurseForge HTTP client".into()))
}
async fn parse<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
) -> Result<CfResp<T>, CfError> {
    if !resp.status().is_success() {
        return Err(CfError::Api(format!("CurseForge API {}", resp.status())));
    }
    crate::services::api::modrinth::bounded_json(resp)
        .await
        .map_err(|_| CfError::Api("CurseForge response is invalid or exceeds 8 MiB limit".into()))
}

// Field names mirror the CurseForge JSON wire format verbatim.
#[allow(non_snake_case)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CfMod {
    pub id: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub downloadCount: i64,
    #[serde(default)]
    pub logo: Option<CfLogo>,
    #[serde(default)]
    pub latestFilesIndexes: Vec<CfFileIndex>,
    /// Only present on the bulk `/v1/mods` endpoint, not on search.
    #[serde(default)]
    pub screenshots: Vec<CfScreenshot>,
}

#[allow(non_snake_case)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CfScreenshot {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub thumbnailUrl: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CfLogo {
    #[serde(default)]
    pub url: Option<String>,
}

#[allow(non_snake_case)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CfFileIndex {
    #[serde(default)]
    pub gameVersion: Option<String>,
    #[serde(default)]
    pub fileId: i64,
    #[serde(default)]
    pub gameVersionTypeId: Option<i64>,
}

#[allow(non_snake_case)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CfFile {
    pub id: i64,
    #[serde(default)]
    pub fileName: String,
    #[serde(default)]
    pub downloadUrl: Option<String>,
    #[serde(default)]
    pub length: i64,
    #[serde(default)]
    pub gameVersions: Vec<String>,
    #[serde(default)]
    pub releaseType: Option<String>,
}

#[derive(Deserialize)]
struct CfResp<T> {
    data: Vec<T>,
}

#[derive(Debug)]
pub enum CfError {
    MissingKey,
    Api(String),
}

impl std::fmt::Display for CfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CfError::MissingKey => {
                write!(f, "A CurseForge API key is required. Add it in Settings.")
            }
            CfError::Api(e) => write!(f, "{e}"),
        }
    }
}

impl From<CfError> for String {
    fn from(e: CfError) -> Self {
        e.to_string()
    }
}

fn loaders_id(loader: &str) -> Option<i64> {
    match loader {
        "vanilla" => Some(0),
        "forge" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    }
}

async fn get<T: serde::de::DeserializeOwned>(key: &str, url: &str) -> Result<Vec<T>, CfError> {
    if key.trim().is_empty() {
        return Err(CfError::MissingKey);
    }
    let resp = client()?
        .get(url)
        .header("x-api-key", key)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|_| CfError::Api("CurseForge request failed or timed out".into()))?;
    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Err(CfError::Api("CurseForge API key rejected (401)".into()));
    }
    if !resp.status().is_success() {
        return Err(CfError::Api(format!("CurseForge API {}", resp.status())));
    }
    let data: CfResp<T> = parse(resp).await?;
    Ok(data.data)
}

pub async fn search(
    key: &str,
    query: &str,
    game_version: &str,
    loader: &str,
    limit: i64,
) -> Result<Vec<CfMod>, String> {
    let mut url = format!(
        "https://api.curseforge.com/v1/mods/search?gameId=432&searchFilter={}&sortField=6&sortOrder=desc&pageSize={}",
        crate::services::utils::download::urlencode(query),
        limit.clamp(1, 50)
    );
    if !game_version.is_empty() {
        url.push_str(&format!(
            "&gameVersion={}",
            crate::services::utils::download::urlencode(game_version)
        ));
    }
    if let Some(id) = loaders_id(loader) {
        url.push_str(&format!("&modLoaderType={id}"));
    }
    get(key, &url).await.map_err(Into::into)
}

/// Fetches full mod records (incl. `screenshots`) for the given ids in one call.
pub async fn mods_bulk(key: &str, ids: &[String]) -> Result<Vec<CfMod>, String> {
    if key.trim().is_empty() {
        return Err(CfError::MissingKey.into());
    }
    if ids.len() > 100 {
        return Err("Too many CurseForge project IDs".into());
    }
    let num_ids: Vec<i64> = ids.iter().filter_map(|s| s.parse().ok()).collect();
    if num_ids.is_empty() {
        return Ok(Vec::new());
    }
    let body = serde_json::json!({ "modIds": num_ids });
    let resp = client()?
        .post("https://api.curseforge.com/v1/mods")
        .header("x-api-key", key)
        .header("Accept", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|_| CfError::Api("CurseForge request failed or timed out".into()))?;
    if !resp.status().is_success() {
        return Err(CfError::Api(format!("CurseForge API {}", resp.status())).into());
    }
    let data: CfResp<CfMod> = parse(resp).await?;
    Ok(data.data)
}

pub async fn files(key: &str, project_id: i64) -> Result<Vec<CfFile>, String> {
    let url = format!("https://api.curseforge.com/v1/mods/{project_id}/files?pageSize=1000");
    get(key, &url).await.map_err(Into::into)
}

pub async fn file_download_url(
    key: &str,
    project_id: i64,
    file_id: i64,
) -> Result<Option<String>, String> {
    let files = files(key, project_id).await?;
    Ok(files
        .into_iter()
        .find(|f| f.id == file_id)
        .and_then(|f| f.downloadUrl))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::server::mods::tests::http_once;
    #[tokio::test]
    async fn missing_key_403_malformed_bounded_and_redirect_never_forward_credentials() {
        assert!(matches!(
            get::<CfMod>("", "http://127.0.0.1:1").await,
            Err(CfError::MissingKey)
        ));
        for (status, body) in [
            ("403 Forbidden", b"denied".to_vec()),
            ("200 OK", b"{invalid".to_vec()),
            ("200 OK", vec![b' '; 8 * 1024 * 1024 + 1]),
        ] {
            let (url, thread) = http_once(status, body, "");
            let e = get::<CfMod>("fixture-not-a-user-key", &url)
                .await
                .unwrap_err()
                .to_string();
            assert!(!e.contains("fixture-not-a-user-key"));
            tokio::task::spawn_blocking(move || thread.join().unwrap())
                .await
                .unwrap();
        }
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let location = format!(
            "Location: http://{}/secret-target\r\n",
            target.local_addr().unwrap()
        );
        let (url, thread) = http_once("302 Found", vec![], &location);
        assert!(get::<CfMod>("fixture-not-a-user-key", &url).await.is_err());
        let request = tokio::task::spawn_blocking(move || thread.join().unwrap())
            .await
            .unwrap();
        assert!(request.to_ascii_lowercase().contains("x-api-key:"));
        assert!(
            target.accept().is_err(),
            "No request at all, hence no key, reached the redirect target"
        );
    }
}
