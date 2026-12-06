//! CurseForge REST v1: Data Packs class only. Kept separate from the
//! catalog-only Mods provider and its older File DTO.
use super::*;
use crate::services::server::{
    files,
    mods::media,
    worlds::{CatalogFile, MAX_PACK_BYTES},
};

const BASE: &str = "https://api.curseforge.com/v1";
const GAME: u32 = 432;
const MAX_FILES: usize = 50;
const LIMITATION: &str =
    "CurseForge direct download is unavailable. Use Install ZIP with a compatible file.";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Category {
    id: u32,
    game_id: u32,
    is_class: Option<bool>,
    slug: String,
    #[serde(default)]
    url: String,
}

fn data_pack_class(categories: Vec<Category>) -> Result<u32, String> {
    // https://docs.curseforge.com/rest-api/#get-categories defines classesOnly
    // and the slug/url fields. The public Minecraft section is /minecraft/data-packs.
    let mut classes = categories.into_iter().filter(|c| {
        c.game_id == GAME
            && c.id > 0
            && c.is_class == Some(true)
            && (c.slug == "data-packs"
                || reqwest::Url::parse(&c.url).is_ok_and(|u| {
                    u.scheme() == "https"
                        && u.host_str() == Some("www.curseforge.com")
                        && u.path().trim_end_matches('/') == "/minecraft/data-packs"
                }))
    });
    let class = classes.next().filter(|_| classes.next().is_none());
    class
        .map(|c| c.id)
        .ok_or_else(|| "CurseForge did not expose the Minecraft Data Packs class".into())
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Project {
    pub id: u32,
    game_id: u32,
    pub class_id: Option<u32>,
    pub name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub download_count: i64,
    pub logo: Option<CfLogo>,
    #[serde(default)]
    pub screenshots: Vec<CfScreenshot>,
    pub allow_mod_distribution: Option<bool>,
    is_available: Option<bool>,
}
impl Project {
    fn in_class(&self, class: u32) -> bool {
        self.game_id == GAME && self.class_id == Some(class) && self.id > 0
    }
    pub fn allows_download(&self) -> bool {
        self.allow_mod_distribution != Some(false) && self.is_available != Some(false)
    }
}

pub(crate) async fn search(
    key: &str,
    query: &str,
    mc: &str,
    retired: impl Fn() -> bool,
) -> Result<Vec<Project>, String> {
    search_at(BASE, key, query, mc, retired).await
}
async fn search_at(
    base: &str,
    key: &str,
    query: &str,
    mc: &str,
    retired: impl Fn() -> bool,
) -> Result<Vec<Project>, String> {
    if retired() {
        return Err("Operation cancelled".into());
    }
    let categories = get(
        key,
        &format!("{base}/categories?gameId={GAME}&classesOnly=true"),
    )
    .await?;
    // Categories was already sent. A retired search must not start the
    // second HTTP request even if the categories future won the wakeup race.
    if retired() {
        return Err("Operation cancelled".into());
    }
    let class = data_pack_class(categories)?;
    let url = search_url(base, class, query, mc)?;
    if retired() {
        return Err("Operation cancelled".into());
    }
    Ok(get::<Project>(key, url.as_str())
        .await?
        .into_iter()
        .filter(|p| p.in_class(class))
        .take(40)
        .collect())
}

fn search_url(base: &str, class: u32, query: &str, mc: &str) -> Result<reqwest::Url, String> {
    let mut url = reqwest::Url::parse(&format!("{base}/mods/search"))
        .map_err(|_| "Invalid catalog endpoint")?;
    url.query_pairs_mut()
        .append_pair("gameId", "432")
        .append_pair("classId", &class.to_string())
        .append_pair("pageSize", "40");
    if query.trim().is_empty() {
        url.set_query(Some(&format!(
            "{}&{DOWNLOAD_SORT}",
            url.query().unwrap_or_default()
        )));
    } else {
        url.query_pairs_mut().append_pair("searchFilter", query);
    }
    if let Some(mc) = crate::services::server::worlds::game_version_filter(mc) {
        url.query_pairs_mut().append_pair("gameVersion", mc);
    }
    Ok(url)
}

#[derive(Deserialize)]
struct Single<T> {
    data: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    game_id: u32,
    mod_id: u32,
    is_available: bool,
    #[serde(default)]
    is_early_access_content: bool,
    file_name: String,
    file_date: chrono::DateTime<chrono::Utc>,
    file_length: u64,
    download_url: Option<String>,
    #[serde(default)]
    game_versions: Vec<String>,
    #[serde(default)]
    hashes: Vec<Hash>,
}

#[derive(Deserialize)]
struct Hash {
    algo: u32,
    value: String,
}

pub(crate) async fn artifact(
    key: &str,
    class: u32,
    project: u32,
    mc: &str,
) -> Result<CatalogFile, String> {
    artifact_at(BASE, key, class, project, mc).await
}
pub(crate) async fn gallery(
    key: &str,
    class: u32,
    project: u32,
) -> Result<Vec<CfScreenshot>, String> {
    let p: Single<Project> = get_response(key, &format!("{BASE}/mods/{project}")).await?;
    if p.data.id != project || !p.data.in_class(class) {
        return Err("Datapack project is no longer available".into());
    }
    Ok(p.data.screenshots)
}
async fn artifact_at(
    base: &str,
    key: &str,
    class: u32,
    project: u32,
    mc: &str,
) -> Result<CatalogFile, String> {
    let p: Single<Project> = get_response(key, &format!("{base}/mods/{project}")).await?;
    if p.data.id != project || !p.data.in_class(class) || !p.data.allows_download() {
        return Err(LIMITATION.into());
    }
    let mut url = reqwest::Url::parse(&format!("{base}/mods/{project}/files?pageSize={MAX_FILES}"))
        .map_err(|_| "Invalid catalog endpoint")?;
    let mc = crate::services::server::worlds::game_version_filter(mc);
    if let Some(mc) = mc {
        url.query_pairs_mut().append_pair("gameVersion", mc);
    }
    select(get(key, url.as_str()).await?, project, mc)
}

fn select(candidates: Vec<File>, project: u32, mc: Option<&str>) -> Result<CatalogFile, String> {
    if candidates.len() > MAX_FILES {
        return Err("CurseForge returned more than 50 datapack files".into());
    }
    // Exact File.gameVersions, not the project summary/version index or range.
    let mut compatible = candidates.into_iter().filter(|f| {
        f.game_id == GAME
            && f.mod_id == project
            && mc.map_or(!f.game_versions.is_empty(), |v| {
                f.game_versions.iter().any(|s| s == v)
            })
            && f.file_name.to_ascii_lowercase().ends_with(".zip")
    });
    let first = compatible.next().ok_or("No compatible datapack version")?;
    // Only consider downloads explicitly supplied by the official response.
    // Prefer the first eligible row on tied dates. Digest verification of the
    // chosen artifact is a separate, terminal step, not another fallback.
    let (f, url) = std::iter::once(first)
        .chain(compatible)
        .filter_map(|mut f| {
            let url = f.download_url.take()?;
            (f.is_available
                && !f.is_early_access_content
                && f.file_length <= MAX_PACK_BYTES
                && files::validate_name(&f.file_name).is_ok()
                && media::http_url(&url).is_ok())
            .then_some((f, url))
        })
        .enumerate()
        .max_by_key(|(i, (f, _))| (f.file_date, std::cmp::Reverse(*i)))
        .map(|(_, row)| row)
        .ok_or(LIMITATION)?;
    let hashes = f
        .hashes
        .into_iter()
        .map(|h| {
            let algo = match h.algo {
                1 => "sha1",
                2 => "md5",
                _ => "unknown",
            };
            (algo.to_string(), h.value)
        })
        .collect();
    Ok(CatalogFile {
        url,
        name: f.file_name,
        size: Some(f.file_length),
        hashes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn official_categories_and_search_filter_do_not_admit_other_classes() {
        let categories = json!([
            {"id":88,"gameId":432,"isClass":false,"slug":"data-packs"},
            {"id":6945,"gameId":432,"isClass":true,"slug":"data-packs"},
            {"id":12,"gameId":432,"isClass":true,"slug":"texture-packs"}
        ]);
        assert_eq!(
            data_pack_class(serde_json::from_value(categories.clone()).unwrap()).unwrap(),
            6945
        );
        assert!(data_pack_class(
            serde_json::from_value(json!([categories[0], categories[2]])).unwrap()
        )
        .is_err());
        let query = search_url(BASE, 6945, "cedar & trails", "1.20.4").unwrap();
        assert_eq!(
            query.query().unwrap(),
            "gameId=432&classId=6945&pageSize=40&searchFilter=cedar+%26+trails&gameVersion=1.20.4"
        );
        assert_eq!(
            search_url(BASE, 6945, " \t", "1.20.4")
                .unwrap()
                .query()
                .unwrap(),
            "gameId=432&classId=6945&pageSize=40&sortField=6&sortOrder=desc&gameVersion=1.20.4"
        );
        assert!(!search_url(BASE, 6945, "cedar", ".*")
            .unwrap()
            .query()
            .unwrap()
            .contains("gameVersion"));
    }

    #[tokio::test]
    async fn retired_datapack_search_does_not_send_after_held_categories() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let retired = AtomicBool::new(false);
        let mut search = std::pin::pin!(search_at(&base, "synthetic-only", "", "1.20.4", || {
            retired.load(Ordering::Acquire)
        }));
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let categories_request = async {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                assert_eq!(line, "GET /categories?gameId=432&classesOnly=true HTTP/1.1\r\n");
                loop {
                    line.clear();
                    assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
                    if line == "\r\n" {
                        return stream.into_inner();
                    }
                }
            };
            let mut stream = tokio::select! {
                stream = categories_request => stream,
                _ = &mut search => panic!("search finished before categories arrived"),
            };
            // The server has received Categories but intentionally has sent no
            // response. Resume the same search future after retirement, with
            // no outer select! cancellation that could mask a missing check.
            retired.store(true, Ordering::Release);
            let body = r#"{"data":[{"id":6945,"gameId":432,"isClass":true,"slug":"data-packs"}]}"#;
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            drop(stream);
            let result = tokio::select! {
                result = &mut search => result,
                _ = listener.accept() => panic!("retired search opened a second HTTP connection"),
            };
            assert_eq!(result.err().as_deref(), Some("Operation cancelled"));
        })
        .await
        .expect("loopback categories barrier deadline");
    }

    fn file(mc: &str, url: Option<&str>) -> File {
        serde_json::from_value(file_json(mc, url)).unwrap()
    }

    fn file_json(mc: &str, url: Option<&str>) -> serde_json::Value {
        json!({"gameId":432,"modId":23,"isAvailable":true,
            "fileName":"synthetic.zip","fileDate":"2026-11-19T12:00:00Z","fileLength":500,
            "downloadUrl":url,"gameVersions":[mc],"releaseType":1,"hashes":[{"algo":1,"value":"fixture"}]})
    }

    async fn artifact_fixture(
        allow: bool,
        response: Option<Vec<serde_json::Value>>,
    ) -> Result<CatalogFile, String> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let serve = async move {
            let mut responses = vec![(
                "/mods/23",
                json!({"data":{"id":23,"gameId":432,"classId":6945,"name":"fixture","allowModDistribution":allow}}),
            )];
            if let Some(files) = response {
                responses.push((
                    "/mods/23/files?pageSize=50&gameVersion=1.20.4",
                    json!({"data":files}),
                ));
            }
            for (path, value) in responses {
                let (stream, _) = listener.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                stream.read_line(&mut line).await.unwrap();
                assert_eq!(line, format!("GET {path} HTTP/1.1\r\n"));
                let mut have_key = false;
                loop {
                    line.clear();
                    assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    have_key |= line
                        .trim_end()
                        .eq_ignore_ascii_case("x-api-key: synthetic-only");
                }
                assert!(have_key);
                let bytes = value.to_string();
                stream.get_mut().write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bytes}", bytes.len()).as_bytes()).await.unwrap();
            }
        };
        let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(
                artifact_at(&base, "synthetic-only", 6945, 23, "1.20.4"),
                serve
            )
        })
        .await
        .unwrap();
        result
    }

    #[tokio::test]
    async fn official_fallback_uses_newest_eligible_file_and_honors_project_denial() {
        let older = file_json("1.20.4", Some("https://fixture.invalid/older.zip"));
        let mut eligible = file_json("1.20.4", Some("https://fixture.invalid/eligible.zip"));
        eligible["fileDate"] = json!("2026-11-19T13:00:00Z");
        let mut unavailable = file_json("1.20.4", Some("https://fixture.invalid/unavailable.zip"));
        unavailable["isAvailable"] = json!(false);
        let mut early = file_json("1.20.4", Some("https://fixture.invalid/early.zip"));
        early["isEarlyAccessContent"] = json!(true);
        let mut unusable = [
            unavailable,
            early,
            file_json("1.20.4", None),
            file_json("1.20.4", Some("http://fixture.invalid/plain.zip")),
            file_json(
                "1.20.4",
                Some("https://credentials@fixture.invalid/private.zip"),
            ),
        ];
        for row in &mut unusable {
            row["fileDate"] = json!("2026-11-19T15:00:00Z");
        }
        let mut wrong_version = file_json("1.21", Some("https://fixture.invalid/wrong.zip"));
        wrong_version["fileDate"] = json!("2026-11-19T16:00:00Z");

        let mut rows = vec![older, wrong_version.clone(), eligible];
        rows.extend(unusable.clone());
        let selected = artifact_fixture(true, Some(rows)).await.unwrap();
        assert_eq!(selected.url, "https://fixture.invalid/eligible.zip");
        assert_eq!(selected.hashes, [("sha1".into(), "fixture".into())]);
        assert_eq!(
            artifact_fixture(true, Some(unusable.to_vec()))
                .await
                .err()
                .unwrap(),
            LIMITATION
        );
        assert_eq!(
            artifact_fixture(true, Some(vec![wrong_version]))
                .await
                .err()
                .unwrap(),
            "No compatible datapack version"
        );
        // A denied project must return without making even a files request.
        assert_eq!(
            artifact_fixture(false, None).await.err().unwrap(),
            LIMITATION
        );
    }

    #[tokio::test]
    async fn file_endpoint_enforces_the_actual_response_limit() {
        let row = file_json("1.20.4", Some("https://fixture.invalid/authorized.zip"));
        assert!(artifact_fixture(true, Some(vec![row.clone(); 50]))
            .await
            .is_ok());
        assert_eq!(
            artifact_fixture(true, Some(vec![row; 51]))
                .await
                .err()
                .unwrap(),
            "CurseForge returned more than 50 datapack files"
        );
    }

    #[tokio::test]
    async fn missing_key_denial_and_exact_authorized_version_never_invent_a_url() {
        assert_eq!(
            search_at("http://127.0.0.1:1", "", "fixture", "", || false)
                .await
                .err()
                .unwrap(),
            CfError::MissingKey.to_string()
        );
        let result = select(vec![file("1.20.4", None)], 23, Some("1.20.4"));
        assert_eq!(result.err().unwrap(), LIMITATION);
        let result = select(
            vec![
                file("1.21", Some("https://fixture.invalid/wrong.zip")),
                file("1.20.4", Some("https://fixture.invalid/authorized.zip")),
            ],
            23,
            Some("1.20.4"),
        )
        .unwrap();
        assert_eq!(result.url, "https://fixture.invalid/authorized.zip");
        assert_eq!(result.hashes, [("sha1".into(), "fixture".into())]);
        assert!(select(
            vec![file("1.20.4", Some("https://fixture.invalid/file.zip"))],
            24,
            Some("1.20.4")
        )
        .is_err());
        let denied: Project = serde_json::from_value(json!({"id":23,"gameId":432,"classId":6945,"name":"fixture","allowModDistribution":false})).unwrap();
        assert!(denied.in_class(6945));
        assert!(!denied.in_class(12));
        assert!(!denied.allows_download());
    }
}
