//! Quilt loader installation (Quilt Meta v3 API).

use std::path::{Path, PathBuf};

use crate::error::{AppError, AppResult};
use crate::http;

const QUILT_META: &str = "https://meta.quiltmc.org/v3";

pub struct QuiltManager {
    #[allow(dead_code)]
    pub game_dir: PathBuf,
    pub lib_dir: PathBuf,
}

impl QuiltManager {
    pub fn new(game_dir: &Path) -> Self {
        Self {
            game_dir: game_dir.to_path_buf(),
            lib_dir: game_dir.join("libraries"),
        }
    }

    /// List available Quilt loader builds for a Minecraft version.
    pub fn get_available_versions(&self, mc_version: Option<&str>) -> AppResult<serde_json::Value> {
        let url = if let Some(mcv) = mc_version {
            format!("{QUILT_META}/versions/loader/{mcv}")
        } else {
            format!("{QUILT_META}/versions/loader")
        };
        let (status, body) = http::http_get(&url)
            .map_err(|e| AppError::Http(format!("Quilt Meta API error: {e}")))?;
        if status != 200 {
            return Err(AppError::Loader(format!(
                "Quilt Meta API returned HTTP {status}"
            )));
        }
        Ok(serde_json::from_slice(&body)?)
    }

    /// Fetch the Quilt launcher profile JSON.
    fn fetch_profile(
        &self,
        mc_version: &str,
        loader_version: &str,
    ) -> AppResult<serde_json::Value> {
        let url =
            format!("{QUILT_META}/versions/loader/{mc_version}/{loader_version}/profile/json");
        let (status, body) = http::http_get(&url)
            .map_err(|e| AppError::Http(format!("Quilt profile fetch error: {e}")))?;
        if status != 200 {
            return Err(AppError::Loader(format!(
                "Quilt profile fetch failed ({status}) for {mc_version}/{loader_version}"
            )));
        }
        Ok(serde_json::from_slice(&body)?)
    }

    /// Pick the requested loader version, or prefer the newest non-beta build
    /// before falling back to the first entry.
    pub fn select_loader_version<'a>(
        arr: &'a [serde_json::Value],
        requested: Option<&str>,
    ) -> Option<&'a str> {
        if let Some(req) = requested {
            return arr
                .iter()
                .filter_map(|entry| entry["loader"]["version"].as_str())
                .find(|ver| *ver == req);
        }
        arr.iter()
            .filter_map(|entry| entry["loader"]["version"].as_str())
            .find(|ver| !ver.contains("beta") && !ver.contains("alpha"))
            .or_else(|| {
                arr.first()
                    .and_then(|entry| entry["loader"]["version"].as_str())
            })
    }

    /// Install Quilt loader and download all required libraries in parallel.
    pub fn install(
        &self,
        mc_version: &str,
        loader_version_id: Option<&str>,
    ) -> AppResult<(Vec<PathBuf>, serde_json::Value)> {
        crate::util::validate_component(mc_version)?;
        let versions = self.get_available_versions(Some(mc_version))?;
        let arr = versions
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| {
                AppError::Loader(format!("No Quilt loader found for Minecraft {mc_version}"))
            })?;

        let loader_ver = Self::select_loader_version(arr, loader_version_id)
            .ok_or_else(|| {
                AppError::Loader(format!(
                    "Quilt loader version '{}' not found for MC {mc_version}",
                    loader_version_id.unwrap_or("latest")
                ))
            })?
            .to_string();

        crate::info!(
            "Installing Quilt Loader {} for Minecraft {}...",
            loader_ver,
            mc_version
        );

        let profile = self.fetch_profile(mc_version, &loader_ver)?;
        let mut all_jars = Vec::new();

        if let Some(libs) = profile["libraries"].as_array() {
            crate::info!("Profile: {} libraries to verify/download", libs.len());
            let mut batch_items = Vec::with_capacity(libs.len());
            for lib in libs {
                let name = lib["name"].as_str().unwrap_or("");
                let url_base = lib["url"]
                    .as_str()
                    .unwrap_or("https://maven.quiltmc.org/repository/release/");
                let rel_path = crate::util::maven_rel_path(name)?;
                let jar_path = self.lib_dir.join(&rel_path);
                let full_url = format!("{}/{}", url_base.trim_end_matches('/'), rel_path);
                let label = name.split(':').nth(1).unwrap_or("quilt-lib").to_string();
                let sha1 = lib["sha1"].as_str().map(String::from);
                let expected_size = lib["size"].as_u64();
                batch_items.push(http::BatchItem {
                    url: full_url,
                    fallback_urls: Vec::new(),
                    dest: jar_path.clone(),
                    label,
                    sha1,
                    expected_size,
                });
                all_jars.push(jar_path);
            }
            http::download_batch(batch_items, http::BatchOptions::new("Quilt libraries", 16))
                .map_err(|e| AppError::Http(format!("Failed to download Quilt libraries: {e}")))?;
        }

        crate::success!("Quilt {} installed ({} jars)", loader_ver, all_jars.len());

        let profile_path = self
            .lib_dir
            .join("quilt")
            .join(format!("quilt-profile-{mc_version}.json"));
        crate::util::atomic_write(&profile_path, &serde_json::to_vec_pretty(&profile)?)?;

        Ok((all_jars, profile))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_stable_quilt_version_unless_requested() {
        let arr = vec![
            serde_json::json!({"loader": {"version": "0.27.0-beta.1"}}),
            serde_json::json!({"loader": {"version": "0.26.4"}}),
            serde_json::json!({"loader": {"version": "0.26.3"}}),
        ];
        assert_eq!(
            QuiltManager::select_loader_version(&arr, None),
            Some("0.26.4")
        );
        assert_eq!(
            QuiltManager::select_loader_version(&arr, Some("0.27.0-beta.1")),
            Some("0.27.0-beta.1")
        );
        assert_eq!(
            QuiltManager::select_loader_version(&arr, Some("9.9.9")),
            None
        );
    }
}
