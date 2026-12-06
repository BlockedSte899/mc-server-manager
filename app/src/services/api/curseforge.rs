use serde::{Deserialize, Serialize};
pub(crate) mod datapacks;

// CurseForge REST v1 / Search Mods: ModsSearchSortField.TotalDownloads = 6.
// https://docs.curseforge.com/rest-api/#tocS_ModsSearchSortField
const DOWNLOAD_SORT: &str = "sortField=6&sortOrder=desc";

#[derive(Clone, Copy)]
pub(crate) enum MinecraftClass {
    Mods = 6,
    BukkitPlugins = 5,
}

fn client() -> Result<reqwest::Client, CfError> {
    // Never forward the credential header through ANY redirect, even same-host.
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(45))
        .build()
        .map_err(|_| CfError::Api("Cannot initialize CurseForge HTTP client".into()))
}
async fn parse<T: serde::de::DeserializeOwned>(resp: reqwest::Response) -> Result<T, CfError> {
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
    Ok(get_response::<CfResp<T>>(key, url).await?.data)
}

async fn get_response<T: serde::de::DeserializeOwned>(key: &str, url: &str) -> Result<T, CfError> {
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
    parse(resp).await
}

pub async fn search(
    key: &str,
    query: &str,
    game_version: &str,
    loader: &str,
    limit: i64,
) -> Result<Vec<CfMod>, String> {
    let url = search_url(
        "https://api.curseforge.com/v1",
        None,
        query,
        game_version,
        loader,
        limit,
    );
    get(key, &url).await.map_err(Into::into)
}

fn search_url(
    base: &str,
    class: Option<MinecraftClass>,
    query: &str,
    game_version: &str,
    loader: &str,
    limit: i64,
) -> String {
    let mut url = format!(
        "{base}/mods/search?gameId=432&{DOWNLOAD_SORT}&pageSize={}",
        limit.clamp(1, 50)
    );
    if !query.trim().is_empty() {
        url.push_str(&format!(
            "&searchFilter={}",
            crate::services::utils::download::urlencode(query)
        ));
    }
    if let Some(class) = class {
        url.push_str(&format!("&classId={}", class as u32));
    }
    if !game_version.is_empty() {
        url.push_str(&format!(
            "&gameVersion={}",
            crate::services::utils::download::urlencode(game_version)
        ));
    }
    if let Some(id) =
        loaders_id(loader).filter(|_| !matches!(class, Some(MinecraftClass::BukkitPlugins)))
    {
        url.push_str(&format!("&modLoaderType={id}"));
    }
    url
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScopedMod {
    game_id: u32,
    class_id: Option<u32>,
    #[serde(flatten)]
    project: CfMod,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pagination {
    index: usize,
    page_size: usize,
    result_count: usize,
    total_count: u64,
}
#[derive(Deserialize)]
struct SearchPage {
    data: Vec<ScopedMod>,
    #[serde(default)]
    pagination: Option<Pagination>,
}
pub(crate) async fn minecraft_search_page(
    key: &str,
    class: MinecraftClass,
    query: &str,
    mc: &str,
    loader: &str,
    limit: usize,
    index: usize,
) -> Result<(Vec<CfMod>, Option<u64>), String> {
    let url = page_url(
        "https://api.curseforge.com/v1",
        class,
        query,
        mc,
        loader,
        limit,
        index,
    )?;
    parse_page(
        get_response::<SearchPage>(key, &url).await?,
        class,
        limit,
        index,
    )
}
fn page_url(
    base: &str,
    class: MinecraftClass,
    query: &str,
    mc: &str,
    loader: &str,
    limit: usize,
    index: usize,
) -> Result<String, String> {
    if !(1..=50).contains(&limit) || index.checked_add(limit).is_none_or(|end| end > 10000) {
        return Err("CurseForge page exceeds catalog boundary".into());
    }
    Ok(format!(
        "{}&index={index}",
        search_url(base, Some(class), query, mc, loader, limit as i64)
    ))
}
fn parse_page(
    page: SearchPage,
    class: MinecraftClass,
    limit: usize,
    index: usize,
) -> Result<(Vec<CfMod>, Option<u64>), String> {
    if page.data.len() > limit {
        return Err("Invalid CurseForge page length".into());
    }
    if let Some(p) = &page.pagination {
        if p.index != index
            || p.page_size != limit
            || p.result_count != page.data.len()
            || p.result_count > limit
            || p.total_count < (index + p.result_count) as u64
        {
            return Err("Invalid CurseForge pagination".into());
        }
    }
    let total = page.pagination.map(|p| p.total_count);
    Ok((
        page.data
            .into_iter()
            .filter(|row| {
                row.game_id == 432 && row.class_id == Some(class as u32) && row.project.id > 0
            })
            .map(|row| row.project)
            .collect(),
        total,
    ))
}

pub(crate) async fn minecraft_search(
    key: &str,
    class: MinecraftClass,
    query: &str,
    mc: &str,
    loader: &str,
) -> Result<Vec<CfMod>, String> {
    let url = search_url(
        "https://api.curseforge.com/v1",
        Some(class),
        query,
        mc,
        loader,
        40,
    );
    scoped_search(key, &url, class).await
}

async fn scoped_search(key: &str, url: &str, class: MinecraftClass) -> Result<Vec<CfMod>, String> {
    Ok(get::<ScopedMod>(key, url)
        .await?
        .into_iter()
        .filter(|row| {
            row.game_id == 432 && row.class_id == Some(class as u32) && row.project.id > 0
        })
        .take(40)
        .map(|row| row.project)
        .collect())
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
    async fn page_search_uses_wire_pagination_and_enforces_representable_cap() {
        for class in [MinecraftClass::Mods, MinecraftClass::BukkitPlugins] {
            for index in [0, 20, 40] {
                let count = if index == 40 { 5 } else { 20 };
                let body = serde_json::json!({"data":(index..index+count).map(|i|serde_json::json!({"id":i+1,"gameId":432,"classId":class as u32})).collect::<Vec<_>>(),"pagination":{"index":index,"pageSize":20,"resultCount":count,"totalCount":45}});
                let (base, thread) = http_once("200 OK", serde_json::to_vec(&body).unwrap(), "");
                let url = page_url(&base, class, "", "1.21.1", "fabric", 20, index).unwrap();
                let (items, total) = parse_page(
                    get_response::<SearchPage>("fixture", &url).await.unwrap(),
                    class,
                    20,
                    index,
                )
                .unwrap();
                assert_eq!(items.len(), count);
                assert_eq!(total, Some(45));
                let request = thread.join().unwrap();
                assert!(
                    request.contains("pageSize=20") && request.contains(&format!("index={index}"))
                );
                assert!(
                    request.contains("gameVersion=1.21.1")
                        && request.contains(&format!("classId={}", class as u32))
                );
            }
        }
        assert!(page_url(
            "https://example.invalid",
            MinecraftClass::Mods,
            "",
            "",
            "",
            50,
            9950
        )
        .is_ok());
        assert!(page_url(
            "https://example.invalid",
            MinecraftClass::Mods,
            "",
            "",
            "",
            50,
            9951
        )
        .is_err());
        assert!(page_url(
            "https://example.invalid",
            MinecraftClass::Mods,
            "",
            "",
            "",
            51,
            0
        )
        .is_err());
        let bad: SearchPage = serde_json::from_str(r#"{"data":[],"pagination":{"index":20,"pageSize":20,"resultCount":0,"totalCount":45}}"#).unwrap();
        assert!(parse_page(bad, MinecraftClass::Mods, 20, 0).is_err());
        let unknown: SearchPage = serde_json::from_str(r#"{"data":[]}"#).unwrap();
        assert_eq!(
            parse_page(unknown, MinecraftClass::Mods, 20, 0).unwrap().1,
            None
        );
    }
    #[tokio::test]
    async fn minecraft_popular_search_keeps_server_side_sort_class_and_filters() {
        let body = br#"{"data":[{"id":1,"gameId":432,"classId":6},{"id":2,"gameId":432,"classId":5},{"id":3,"gameId":7,"classId":5},{"id":4,"gameId":432,"classId":5},{"id":5,"gameId":432}]}"#;
        for (class, loader, expected, ids) in [
            (
                MinecraftClass::Mods,
                "fabric",
                "classId=6&gameVersion=1.21.1&modLoaderType=4",
                vec![1],
            ),
            (
                MinecraftClass::BukkitPlugins,
                "paper",
                "classId=5&gameVersion=1.21.1",
                vec![2, 4],
            ),
        ] {
            let (base, server) = http_once("200 OK", body.to_vec(), "");
            let url = search_url(&base, Some(class), " \t", "1.21.1", loader, 40);
            let rows = scoped_search("synthetic-only", &url, class).await.unwrap();
            assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), ids);
            let request = server.join().unwrap();
            assert!(request.starts_with(&format!("GET /mods/search?gameId=432&sortField=6&sortOrder=desc&pageSize=40&{expected} HTTP/1.1")), "{request}");
        }
        assert!(matches!(
            get::<ScopedMod>(" ", "http://127.0.0.1:1").await,
            Err(CfError::MissingKey)
        ));
    }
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
