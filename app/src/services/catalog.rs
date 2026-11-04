//! Catalog semantics shared by Launch and the future creation wizard.
use crate::services::{api, utils::mcver::newest_first};
use std::{future::Future, pin::Pin};

pub type Job<T> = Pin<Box<dyn Future<Output = T> + Send>>;
pub fn needs_loader(core: &str) -> bool {
    matches!(core, "forge" | "neoforge" | "fabric" | "quilt")
}
#[derive(Debug, PartialEq, Eq)]
enum Source {
    Paper(&'static str),
    Vanilla,
    Forge,
    NeoForge,
}
fn version_source(core: &str) -> Result<Source, String> {
    match core {
        "paper" | "purpur" | "spigot" | "bukkit" => Ok(Source::Paper("paper")),
        "velocity" => Ok(Source::Paper("velocity")),
        "vanilla" | "fabric" | "quilt" => Ok(Source::Vanilla),
        "forge" => Ok(Source::Forge),
        "neoforge" => Ok(Source::NeoForge),
        _ => Err(format!("unknown core {core}")),
    }
}
pub async fn core_versions(core: &str, snapshots: bool) -> Result<Vec<String>, String> {
    let versions = match version_source(core)? {
        Source::Paper(project) => api::paper::versions(project).await?,
        Source::Vanilla => api::vanilla::versions(snapshots).await?,
        Source::Forge => api::forge::forge_minecraft_versions().await?,
        Source::NeoForge => api::forge::neoforge_minecraft_versions().await?,
    };
    Ok(newest_first(versions))
}
pub async fn loaders(core: &str, mc: &str) -> Result<Vec<String>, String> {
    match core {
        "forge" => {
            let mut values = api::forge::forge_loaders(mc).await?;
            if let Ok(Some(recommended)) = api::forge::forge_recommended_loader(mc).await {
                if values.contains(&recommended) {
                    values.retain(|v| v != &recommended);
                    values.insert(0, recommended);
                }
            }
            Ok(values)
        }
        "neoforge" => Ok(api::forge::neoforge_loaders_for_mc(
            mc,
            &api::forge::neoforge_versions().await?,
        )),
        "fabric" => api::fabric::fabric_loaders_for(mc).await,
        "quilt" => api::fabric::quilt_loaders_for(mc).await,
        _ => Ok(Vec::new()),
    }
}
pub trait Catalog: Send + Sync {
    fn versions(&self, core: String) -> Job<Result<Vec<String>, String>>;
    fn versions_with_snapshots(
        &self,
        core: String,
        _snapshots: bool,
    ) -> Job<Result<Vec<String>, String>> {
        self.versions(core)
    }
    fn loaders(&self, core: String, mc: String) -> Job<Result<Vec<String>, String>>;
}
pub struct NativeCatalog;
impl Catalog for NativeCatalog {
    fn versions_with_snapshots(
        &self,
        core: String,
        snapshots: bool,
    ) -> Job<Result<Vec<String>, String>> {
        Box::pin(async move {
            core_versions(
                &core,
                snapshots && matches!(core.as_str(), "vanilla" | "fabric" | "quilt"),
            )
            .await
        })
    }
    fn versions(&self, core: String) -> Job<Result<Vec<String>, String>> {
        Box::pin(async move { core_versions(&core, false).await })
    }
    fn loaders(&self, core: String, mc: String) -> Job<Result<Vec<String>, String>> {
        Box::pin(async move { loaders(&core, &mc).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_core_mapping_sort_and_neoforge_year_scheme() {
        for core in ["paper", "purpur", "spigot", "bukkit"] {
            assert_eq!(version_source(core).unwrap(), Source::Paper("paper"));
            assert!(!needs_loader(core));
        }
        for core in ["vanilla", "fabric", "quilt"] {
            assert_eq!(version_source(core).unwrap(), Source::Vanilla);
        }
        assert_eq!(
            version_source("velocity").unwrap(),
            Source::Paper("velocity")
        );
        assert_eq!(version_source("forge").unwrap(), Source::Forge);
        assert_eq!(version_source("neoforge").unwrap(), Source::NeoForge);
        assert!(version_source("../unknown").is_err());
        assert_eq!(
            newest_first(vec!["1.9".into(), "26.1".into(), "1.21.1".into()]),
            ["26.1", "1.21.1", "1.9"]
        );
        let all = vec!["26.1.2".into(), "21.1.144".into(), "26.1.1".into()];
        assert_eq!(
            api::forge::neoforge_loaders_for_mc("26.1", &all),
            ["26.1.2", "26.1.1"]
        );
        assert_eq!(
            api::forge::neoforge_loaders_for_mc("1.21.1", &all),
            ["21.1.144"]
        );
    }
}
