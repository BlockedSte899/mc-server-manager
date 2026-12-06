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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_url: Option<String>,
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
            GalleryEntry::Full(g) if g.url.trim().is_empty() => {
                g.raw_url.as_deref().unwrap_or_default()
            }
            GalleryEntry::Full(g) => &g.url,
            GalleryEntry::Url(u) => u,
        }
    }
    pub fn fallback_url(&self) -> Option<&str> {
        match self {
            GalleryEntry::Full(g) if !g.url.trim().is_empty() => g.raw_url.as_deref(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub all_project_types: Vec<String>,
    #[serde(default)]
    pub downloads: i64,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub server_side: Option<String>,
    #[serde(default)]
    pub client_side: Option<String>,
    #[serde(default)]
    pub game_versions: Vec<String>,
    #[serde(default)]
    pub loaders: Vec<String>,
    /// Search hits don't include it (bulk does); search returns URL strings,
    /// bulk returns objects.
    #[serde(default)]
    pub gallery: Vec<GalleryEntry>,
}

// Direct deserialization retains the legacy search-hit interpretation of an
// ambiguous `versions`-only object. Endpoint DTOs use their own context instead.
impl<'de> Deserialize<'de> for ModrinthProject {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ProjectResponse::deserialize(deserializer)?
            .into_project(true)
            .map_err(serde::de::Error::custom)
    }
}

// `versions` is game versions on search hits, but version IDs on full
// projects. Decode both fields independently and select by endpoint.
#[derive(Deserialize)]
struct ProjectResponse {
    #[serde(default, deserialize_with = "present_string")]
    project_id: Option<String>,
    #[serde(default, deserialize_with = "present_string")]
    id: Option<String>,
    #[serde(default)]
    slug: Option<String>,
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    project_type: String,
    #[serde(default)]
    all_project_types: Vec<String>,
    #[serde(default)]
    downloads: i64,
    #[serde(default)]
    icon_url: Option<String>,
    #[serde(default)]
    server_side: Option<String>,
    #[serde(default)]
    client_side: Option<String>,
    #[serde(default, deserialize_with = "present_string_list")]
    game_versions: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present_string_list")]
    versions: Option<Vec<String>>,
    #[serde(default)]
    loaders: Vec<String>,
    #[serde(default)]
    gallery: Vec<GalleryEntry>,
}
// Missing IDs default to None, but a present ID must be a string (not null).
fn present_string<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

fn present_string_list<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Vec<String>>, D::Error> {
    Vec::<String>::deserialize(deserializer).map(Some)
}

#[cfg(test)]
pub(crate) fn parse_full_project_fixture(json: &str) -> Result<ModrinthProject, String> {
    serde_json::from_str::<ProjectResponse>(json)
        .map_err(|e| e.to_string())?
        .into_project(false)
}
impl ProjectResponse {
    fn into_project(self, search: bool) -> Result<ModrinthProject, String> {
        if self.all_project_types.len() > 32
            || self.all_project_types.iter().any(|kind| kind.len() > 64)
        {
            return Err("Invalid Modrinth project types".into());
        }
        if let (Some(a), Some(b)) = (&self.project_id, &self.id) {
            if a != b {
                return Err("Conflicting Modrinth project IDs".into());
            }
        }
        Ok(ModrinthProject {
            project_id: self.project_id.or(self.id).unwrap_or_default(),
            slug: self.slug,
            title: self.title,
            description: self.description,
            project_type: self.project_type,
            all_project_types: self.all_project_types,
            downloads: self.downloads,
            icon_url: self.icon_url,
            server_side: self.server_side,
            client_side: self.client_side,
            game_versions: self.game_versions.unwrap_or_else(|| {
                if search {
                    self.versions.unwrap_or_default()
                } else {
                    Vec::new()
                }
            }),
            loaders: self.loaders,
            gallery: self.gallery,
        })
    }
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
    let projects: Vec<ProjectResponse> = bounded_json(resp).await?;
    projects
        .into_iter()
        .map(|p| p.into_project(false))
        .collect()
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
    hits: Vec<ProjectResponse>,
    #[serde(default)]
    total_hits: Option<u64>,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}

pub(crate) async fn search_page(
    query: &str,
    project_type: &str,
    loaders: &[String],
    game_version: Option<&str>,
    limit: usize,
    offset: usize,
) -> Result<(Vec<ModrinthProject>, Option<u64>), String> {
    let url = search_page_url(query, project_type, loaders, game_version, limit, offset)?;
    read_search_page(&client()?, &url, limit, offset).await
}
async fn read_search_page(
    client: &reqwest::Client,
    url: &str,
    limit: usize,
    offset: usize,
) -> Result<(Vec<ModrinthProject>, Option<u64>), String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Modrinth search: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Modrinth search {}", resp.status()));
    }
    let data: SearchResp = bounded_json(resp).await?;
    if data.hits.len() > limit
        || data.offset.is_some_and(|value| value != offset)
        || data.limit.is_some_and(|value| value != limit)
        || data
            .total_hits
            .is_some_and(|total| total < (offset + data.hits.len()) as u64)
    {
        return Err("Invalid Modrinth pagination".into());
    }
    let total = data.total_hits;
    Ok((data.into_projects()?, total))
}
pub(crate) fn search_page_url(
    query: &str,
    project_type: &str,
    loaders: &[String],
    game_version: Option<&str>,
    limit: usize,
    offset: usize,
) -> Result<String, String> {
    if !(1..=100).contains(&limit) || offset > i32::MAX as usize {
        return Err("Invalid Modrinth page".into());
    }
    Ok(format!(
        "{}&offset={offset}",
        search_url(query, project_type, loaders, game_version, limit as i64)?
    ))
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
    data.into_projects()
}
impl SearchResp {
    fn into_projects(self) -> Result<Vec<ModrinthProject>, String> {
        self.hits
            .into_iter()
            .map(|p| p.into_project(true))
            .collect()
    }
}
#[cfg(test)]
pub(crate) fn parse_search_fixture(json: &str) -> Result<Vec<ModrinthProject>, String> {
    serde_json::from_str::<SearchResp>(json)
        .map_err(|e| e.to_string())?
        .into_projects()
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
        let field = if project_type == "datapack" {
            "all_project_types"
        } else {
            "project_type"
        };
        facets.push(vec![format!("{field}:{project_type}")]);
    }
    if let Some(loader) = loaders.first() {
        facets.push(vec![format!("loaders:{loader}")]);
    }
    if let Some(gv) = game_version.filter(|s| !s.trim().is_empty() && *s != ".*") {
        facets.push(vec![format!("versions:{gv}")]);
    }
    let facets_json = serde_json::to_string(&facets).map_err(|e| e.to_string())?;
    let (query, sort) = if query.trim().is_empty() {
        ("", "&index=downloads")
    } else {
        (query, "") // Leave the provider's existing relevance order alone.
    };
    Ok(format!(
        "https://api.modrinth.com/v2/search?query={}&limit={}&facets={}{}",
        urlencode(query),
        limit.clamp(1, 100),
        urlencode(&facets_json),
        sort,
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

#[cfg(test)]
mod project_response_tests {
    use super::*;
    #[tokio::test]
    async fn paged_search_offsets_limits_filters_and_wire_totals_are_real() {
        use crate::services::server::mods::tests::http_once;
        for query in ["", "sodium & light"] {
            for offset in [0, 20, 40] {
                let count = if offset == 40 { 5 } else { 20 };
                let body = serde_json::json!({"hits":(offset..offset+count).map(|i|serde_json::json!({"project_id":format!("p{i}"),"title":"Fixture"})).collect::<Vec<_>>(),"offset":offset,"limit":20,"total_hits":45});
                let (base, thread) = http_once("200 OK", serde_json::to_vec(&body).unwrap(), "");
                let provider =
                    search_page_url(query, "mod", &["fabric".into()], Some("1.21.1"), 20, offset)
                        .unwrap();
                let url = provider.replace("https://api.modrinth.com/v2", &base);
                let (items, total) = read_search_page(&reqwest::Client::new(), &url, 20, offset)
                    .await
                    .unwrap();
                assert_eq!(items.len(), count);
                assert_eq!(total, Some(45));
                let request = thread.join().unwrap();
                assert!(request.contains(&format!("offset={offset}")));
                assert!(request.contains("limit=20"));
                let pairs = reqwest::Url::parse(&provider)
                    .unwrap()
                    .query_pairs()
                    .into_owned()
                    .collect::<HashMap<_, _>>();
                assert_eq!(pairs["query"], query);
                assert!(
                    pairs["facets"].contains("loaders:fabric")
                        && pairs["facets"].contains("versions:1.21.1")
                );
            }
        }
        assert!(search_page_url("", "mod", &[], None, 101, 0).is_err());
        assert!(search_page_url("", "mod", &[], None, 20, usize::MAX).is_err());
        let (url, thread) = http_once(
            "200 OK",
            br#"{"hits":[],"offset":40,"limit":20,"total_hits":45}"#.to_vec(),
            "",
        );
        assert!(read_search_page(&reqwest::Client::new(), &url, 20, 0)
            .await
            .is_err());
        thread.join().unwrap();
        let (url, thread) = http_once("200 OK", br#"{"hits":[]}"#.to_vec(), "");
        assert_eq!(
            read_search_page(&reqwest::Client::new(), &url, 20, 0)
                .await
                .unwrap()
                .1,
            None
        );
        thread.join().unwrap();
    }

    // Exercise the public type and the actual endpoint response envelopes, rather
    // than decoding via serde_json::Value, which would collapse duplicate keys.
    fn decode_id_fixture(object: &str, endpoint: &str) -> Result<ModrinthProject, String> {
        match endpoint {
            "direct" => serde_json::from_str(object).map_err(|e| format!("{e}")),
            "search" => {
                let response: SearchResp =
                    serde_json::from_str(&format!("{{\"hits\":[{object}]}}"))
                        .map_err(|e| format!("{e}"))?;
                response.hits.into_iter().next().unwrap().into_project(true)
            }
            "bulk" => {
                let response: Vec<ProjectResponse> =
                    serde_json::from_str(&format!("[{object}]")).map_err(|e| format!("{e}"))?;
                response.into_iter().next().unwrap().into_project(false)
            }
            _ => unreachable!(),
        }
    }

    fn assert_id_contract(endpoint: &str) {
        for (fields, expected) in [
            ("", ""),
            (r#", "project_id":"project""#, "project"),
            (r#", "id":"project""#, "project"),
            (r#", "project_id":"""#, ""),
            (r#", "id":"""#, ""),
            (r#", "project_id":"project", "id":"project""#, "project"),
            (r#", "id":"project", "project_id":"project""#, "project"),
            (r#", "project_id":"", "id":"""#, ""),
        ] {
            let object = format!(r#"{{"title":"P","versions":["v"]{fields}}}"#);
            let project = decode_id_fixture(&object, endpoint)
                .unwrap_or_else(|e| panic!("{endpoint}: {object}: {e}"));
            assert_eq!(project.project_id, expected, "{endpoint}: {object}");
            assert_eq!(
                project.game_versions,
                if endpoint == "bulk" {
                    vec![]
                } else {
                    vec!["v"]
                }
            );
        }

        for name in ["project_id", "id"] {
            let other = if name == "id" { "project_id" } else { "id" };
            for invalid in ["null", "42", "true", "[]", "{}"] {
                for fields in [
                    format!(r#", "{name}":{invalid}"#),
                    format!(r#", "{name}":{invalid}, "{other}":"valid""#),
                    format!(r#", "{other}":"valid", "{name}":{invalid}"#),
                ] {
                    let object = format!(r#"{{"title":"P"{fields}}}"#);
                    assert!(
                        decode_id_fixture(&object, endpoint).is_err(),
                        "{endpoint}: {object}"
                    );
                }
            }
            for fields in [
                format!(r#", "{name}":"valid", "{name}":"valid""#),
                format!(r#", "{name}":"valid", "{name}":null"#),
                format!(r#", "{name}":null, "{name}":"valid""#),
                format!(r#", "{other}":"valid", "{name}":"valid", "{name}":"valid""#),
            ] {
                let object = format!(r#"{{"title":"P"{fields}}}"#);
                assert!(
                    decode_id_fixture(&object, endpoint).is_err(),
                    "{endpoint}: {object}"
                );
            }
        }
        for fields in [
            r#", "id":"a", "project_id":"b""#,
            r#", "project_id":"b", "id":"a""#,
            r#", "id":"", "project_id":"b""#,
            r#", "id":"a", "project_id":"""#,
        ] {
            let object = format!(r#"{{"title":"P"{fields}}}"#);
            assert!(
                decode_id_fixture(&object, endpoint).is_err(),
                "{endpoint}: {object}"
            );
        }
    }

    #[test]
    fn direct_project_id_presence_and_validation() {
        assert_id_contract("direct");
    }

    #[test]
    fn search_project_id_presence_and_validation() {
        assert_id_contract("search");
    }

    #[test]
    fn bulk_project_id_presence_and_validation() {
        assert_id_contract("bulk");
    }

    #[test]
    fn public_direct_deserialization_keeps_legacy_search_and_canonical_precedence() {
        let legacy: ModrinthProject =
            serde_json::from_str(r#"{"title":"P","versions":["1.21"]}"#).unwrap();
        assert_eq!(legacy.game_versions, ["1.21"]);
        for json in [
            r#"{"title":"P","versions":["id"],"game_versions":["1.21"]}"#,
            r#"{"game_versions":["1.21"],"versions":["id"],"title":"P"}"#,
        ] {
            let p: ModrinthProject = serde_json::from_str(json).unwrap();
            assert_eq!(p.game_versions, ["1.21"]);
            assert_eq!(
                serde_json::to_value(&p).unwrap(),
                serde_json::to_value(&legacy).unwrap()
            );
        }
        for json in [
            r#"{"title":"P","versions":null}"#,
            r#"{"title":"P","versions":3,"game_versions":[]}"#,
            r#"{"title":"P","game_versions":null}"#,
            r#"{"title":"P","versions":[],"versions":[]}"#,
            r#"{"title":"P","game_versions":[],"game_versions":[]}"#,
        ] {
            assert!(serde_json::from_str::<ModrinthProject>(json).is_err());
        }
        let bulk: ProjectResponse =
            serde_json::from_str(r#"{"title":"P","versions":["id"]}"#).unwrap();
        assert!(bulk.into_project(false).unwrap().game_versions.is_empty());
    }

    #[test]
    fn endpoint_version_fields_have_distinct_semantics_and_validate_both() {
        for text in [
            r#"{"id":"p","title":"Project","versions":["projV1"],"game_versions":["26.2"]}"#,
            r#"{"game_versions":["26.2"],"title":"Project","versions":["projV1"],"id":"p"}"#,
        ] {
            let full: ProjectResponse = serde_json::from_str(text).unwrap();
            assert_eq!(full.into_project(false).unwrap().game_versions, ["26.2"]);
        }
        let full: ProjectResponse =
            serde_json::from_str(r#"{"title":"Project","versions":["projV1"]}"#).unwrap();
        assert!(full.into_project(false).unwrap().game_versions.is_empty());
        for text in [
            r#"{"title":"Project","versions":["26.2"]}"#,
            r#"{"title":"Project","game_versions":["26.2"]}"#,
        ] {
            let hit: ProjectResponse = serde_json::from_str(text).unwrap();
            assert_eq!(hit.into_project(true).unwrap().game_versions, ["26.2"]);
        }
        let hit: ProjectResponse =
            serde_json::from_str(r#"{"title":"Project","versions":["projV1"],"game_versions":[]}"#)
                .unwrap();
        assert!(hit.into_project(true).unwrap().game_versions.is_empty());
        for malformed in [
            r#"{"title":"Project","versions":42,"game_versions":["26.2"]}"#,
            r#"{"title":"Project","versions":["26.2"],"game_versions":42}"#,
            r#"{"title":"Project","versions":[],"versions":[]}"#,
            r#"{"title":"Project","versions":null,"game_versions":["26.2"]}"#,
        ] {
            assert!(serde_json::from_str::<ProjectResponse>(malformed).is_err());
        }
        let conflicting: ProjectResponse =
            serde_json::from_str(r#"{"title":"Project","id":"a","project_id":"b"}"#).unwrap();
        assert!(conflicting.into_project(false).is_err());
        let project = serde_json::from_str::<ProjectResponse>(
            r#"{"id":"p","title":"Project","game_versions":["26.2"]}"#,
        )
        .unwrap()
        .into_project(false)
        .unwrap();
        let roundtrip: ModrinthProject =
            serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap();
        assert_eq!(roundtrip.game_versions, ["26.2"]);
    }

    #[tokio::test]
    async fn bounded_http_decodes_search_and_bulk_response_shapes() {
        use crate::services::server::mods::tests::http_once;
        let client = reqwest::Client::new();
        let (url, thread) = http_once(
            "200 OK",
            br#"[{"id":"p","title":"Project","versions":["projV1"],"game_versions":["26.2"]}]"#
                .to_vec(),
            "",
        );
        let response = client.get(url).send().await.unwrap();
        let full: Vec<ProjectResponse> = bounded_json(response).await.unwrap();
        assert_eq!(
            full.into_iter()
                .next()
                .unwrap()
                .into_project(false)
                .unwrap()
                .game_versions,
            ["26.2"]
        );
        thread.join().unwrap();
        let (url, thread) = http_once(
            "200 OK",
            br#"{"hits":[{"project_id":"p","title":"Project","project_type":"mod","all_project_types":["datapack","mod"],"versions":["26.2"]}]}"#.to_vec(),
            "",
        );
        let response = client.get(url).send().await.unwrap();
        let hits: SearchResp = bounded_json(response).await.unwrap();
        let project = hits.into_projects().unwrap().pop().unwrap();
        assert_eq!(project.game_versions, ["26.2"]);
        assert_eq!(project.project_type, "mod");
        assert_eq!(project.all_project_types, ["datapack", "mod"]);
        let roundtrip: ModrinthProject =
            serde_json::from_str(&serde_json::to_string(&project).unwrap()).unwrap();
        assert_eq!(roundtrip.all_project_types, ["datapack", "mod"]);
        thread.join().unwrap();
    }

    #[test]
    fn popularity_keeps_type_loader_and_mc_and_multitype_metadata_is_bounded() {
        for (kind, loader, facet) in [
            ("mod", "fabric", "project_type:mod"),
            ("plugin", "paper", "project_type:plugin"),
            ("datapack", "datapack", "all_project_types:datapack"),
        ] {
            for query in ["", "  \t", "trails & hills"] {
                let url = reqwest::Url::parse(
                    &search_url(query, kind, &[loader.into()], Some("1.20.4"), 40).unwrap(),
                )
                .unwrap();
                let pairs: HashMap<_, _> = url.query_pairs().collect();
                assert_eq!(pairs["query"], query.trim());
                assert_eq!(
                    pairs.get("index").map(|s| s.as_ref()),
                    query.trim().is_empty().then_some("downloads")
                );
                assert_eq!(pairs["limit"], "40");
                let facets: Vec<Vec<String>> = serde_json::from_str(&pairs["facets"]).unwrap();
                assert_eq!(
                    facets,
                    [
                        vec![facet.into()],
                        vec![format!("loaders:{loader}")],
                        vec!["versions:1.20.4".into()]
                    ]
                );
            }
        }
        for invalid in [
            "null".into(),
            r#"["mod",5]"#.into(),
            serde_json::to_string(&["mod"; 33][..]).unwrap(),
            serde_json::to_string(&["a".repeat(65)]).unwrap(),
        ] {
            let json = format!(r#"{{"hits":[{{"title":"P","all_project_types":{invalid}}}]}}"#);
            assert!(parse_search_fixture(&json).is_err());
        }
        assert!(parse_search_fixture(
            r#"{"hits":[{"title":"P","all_project_types":[],"all_project_types":["datapack"]}]}"#
        )
        .is_err());
    }
}
