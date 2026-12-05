//! Mod update checking and application through Modrinth.
//!
//! Installed jars are identified by SHA-1, so this works for mods that were
//! downloaded by any launcher, not only by us.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::error::{AppError, AppResult};
use crate::http;
use crate::mod_manager::ModManager;
use crate::modrinth;

#[derive(Clone, Debug)]
pub struct ModUpdate {
    pub file: PathBuf,
    pub filename: String,
    pub enabled: bool,
    pub project: String,
    pub current: String,
    pub latest: String,
    pub download_url: String,
    pub download_name: String,
    pub download_sha1: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct UpdateCheck {
    pub updates: Vec<ModUpdate>,
    pub up_to_date: usize,
    pub unknown: usize,
}

fn string_list(value: &serde_json::Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Identify installed mods by SHA-1 and return project id -> version number.
/// Used to mark search results and to avoid reinstalling optimization mods.
pub fn installed_projects(
    game_dir: &Path,
    mc_version: &str,
) -> Result<HashMap<String, String>, String> {
    let manager = ModManager::new(game_dir);
    let mods_dir = manager.mods_dir(mc_version);
    let paths: Vec<PathBuf> = std::fs::read_dir(&mods_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            name.ends_with(".jar") || name.ends_with(".jar.disabled")
        })
        .map(|entry| entry.path())
        .collect();
    if paths.is_empty() {
        return Ok(HashMap::new());
    }
    let hashes: Vec<String> = paths
        .par_iter()
        .filter_map(|path| crate::util::sha1_file(path).ok())
        .collect();
    if hashes.is_empty() {
        return Ok(HashMap::new());
    }
    let known = modrinth::lookup_files_by_sha1(&hashes)?;
    let mut projects = HashMap::new();
    for version in known.values() {
        if let Some(project_id) = version["project_id"].as_str() {
            projects.insert(
                project_id.to_string(),
                version["version_number"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            );
        }
    }
    Ok(projects)
}

/// Check all installed jars against the newest version available for the
/// current Minecraft version and loader. Uses parallel SHA-1 hashing and
/// Modrinth batch endpoints (`/version_files/update` + `/projects`) so large
/// modpacks finish in a couple of requests instead of hundreds.
pub fn check(
    game_dir: &Path,
    mc_version: &str,
    loader: Option<&str>,
    include_disabled: bool,
) -> Result<UpdateCheck, String> {
    let manager = ModManager::new(game_dir);
    let mods_dir = manager.mods_dir(mc_version);
    let base_mc = crate::instance::instance_base(game_dir, mc_version);
    let mut files: Vec<(PathBuf, bool)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&mods_dir) {
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let enabled = name.ends_with(".jar");
            let disabled = name.ends_with(".jar.disabled");
            if !(enabled || include_disabled && disabled) {
                continue;
            }
            files.push((entry.path(), enabled));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut result = UpdateCheck::default();
    if files.is_empty() {
        return Ok(result);
    }

    let hashed: Result<Vec<(String, PathBuf, bool)>, String> = files
        .par_iter()
        .map(|(path, enabled)| {
            let hash = crate::util::sha1_file(path)
                .map_err(|error| format!("Cannot hash {}: {error}", path.display()))?;
            Ok((hash, path.clone(), *enabled))
        })
        .collect();
    let hashed = hashed?;

    let mut hashes = Vec::with_capacity(hashed.len());
    let mut by_hash: HashMap<String, (PathBuf, bool)> = HashMap::with_capacity(hashed.len());
    for (hash, path, enabled) in hashed {
        hashes.push(hash.clone());
        by_hash.insert(hash, (path, enabled));
    }
    let known = modrinth::lookup_files_by_sha1(&hashes)?;

    // Batch-resolve project titles in one HTTP call instead of N sequential GETs.
    let mut project_ids: Vec<String> = known
        .values()
        .filter_map(|v| v["project_id"].as_str().map(String::from))
        .collect();
    project_ids.sort();
    project_ids.dedup();
    let mut titles: HashMap<String, String> = HashMap::new();
    if !project_ids.is_empty() {
        if let Ok(batch_projects) = modrinth::get_projects_batch(&project_ids) {
            for (pid, project) in batch_projects {
                let title = project["title"]
                    .as_str()
                    .or_else(|| project["slug"].as_str())
                    .unwrap_or(&pid)
                    .to_string();
                titles.insert(pid, title);
            }
        }
    }

    // Group known hashes by effective loader set so we can query
    // `POST /v2/version_files/update` in minimal batch requests.
    let mut loader_groups: HashMap<Vec<String>, Vec<String>> = HashMap::new();
    for (hash, current) in &known {
        if current["project_id"].as_str().is_none() {
            continue;
        }
        let mut effective: Vec<String> = match loader {
            Some(l) => vec![l.to_string()],
            None => string_list(&current["loaders"]),
        };
        effective.sort();
        effective.dedup();
        loader_groups
            .entry(effective)
            .or_default()
            .push(hash.clone());
    }

    let mut batch_latest: HashMap<String, serde_json::Value> = HashMap::new();
    let mut batch_fallback_needed = false;
    let game_versions = vec![base_mc.clone()];
    for (group_loaders, group_hashes) in &loader_groups {
        if group_loaders.is_empty() {
            batch_fallback_needed = true;
            continue;
        }
        match modrinth::lookup_updates_by_sha1(group_hashes, group_loaders, &game_versions) {
            Ok(updates_map) => batch_latest.extend(updates_map),
            Err(_) => {
                batch_fallback_needed = true;
            }
        }
    }

    for (hash, (path, enabled)) in &by_hash {
        let Some(current) = known.get(hash) else {
            result.unknown += 1;
            continue;
        };
        let Some(project_id) = current["project_id"].as_str() else {
            result.unknown += 1;
            continue;
        };
        let title = match titles.get(project_id) {
            Some(title) => title.clone(),
            None => {
                let title = modrinth::get_project_result(project_id)
                    .ok()
                    .and_then(|project| {
                        project["title"]
                            .as_str()
                            .map(String::from)
                            .or_else(|| project["slug"].as_str().map(String::from))
                    })
                    .unwrap_or_else(|| project_id.to_string());
                titles.insert(project_id.to_string(), title.clone());
                title
            }
        };

        let latest = if let Some(found) = batch_latest.get(hash) {
            Some(found.clone())
        } else if batch_fallback_needed {
            let current_loaders = string_list(&current["loaders"]);
            let effective: Vec<String> = match loader {
                Some(loader) => vec![loader.to_string()],
                None => current_loaders,
            };
            modrinth::latest_compatible(
                project_id,
                (!effective.is_empty()).then_some(effective.as_slice()),
                &base_mc,
            )?
        } else {
            None
        };

        match latest {
            Some(latest) => match plan(&latest, current, path.clone(), *enabled, title) {
                Some(update) => result.updates.push(update),
                None => result.up_to_date += 1,
            },
            None => result.up_to_date += 1,
        }
    }
    result
        .updates
        .sort_by_key(|update| update.project.to_lowercase());
    Ok(result)
}

/// Pure comparison: an update exists when the newest compatible release is
/// newer than the installed one (by publish date, then id).
pub fn plan(
    latest: &serde_json::Value,
    current: &serde_json::Value,
    file: PathBuf,
    enabled: bool,
    title: String,
) -> Option<ModUpdate> {
    let latest_id = latest["id"].as_str()?;
    let current_id = current["id"].as_str()?;
    if latest_id == current_id {
        return None;
    }
    // Never move a mod to a different loader by accident.
    let current_loaders = string_list(&current["loaders"]);
    let latest_loaders = string_list(&latest["loaders"]);
    if !current_loaders.is_empty()
        && !latest_loaders.is_empty()
        && !latest_loaders.iter().any(|candidate| {
            current_loaders
                .iter()
                .any(|current| current.eq_ignore_ascii_case(candidate))
        })
    {
        return None;
    }
    let latest_date = latest["date_published"].as_str().unwrap_or("");
    let current_date = current["date_published"].as_str().unwrap_or("");
    if !latest_date.is_empty() && !current_date.is_empty() && latest_date < current_date {
        // The API returned an older compatible release; do not downgrade.
        return None;
    }
    let primary = modrinth::primary_file(latest)?;
    let url = primary["url"].as_str()?.to_string();
    let filename = primary["filename"].as_str()?.to_string();
    // The filename comes from a remote API and is later joined into mods/.
    // Reject traversal here so an update simply does not appear.
    crate::util::validate_component(&filename).ok()?;
    Some(ModUpdate {
        file,
        filename: filename.clone(),
        enabled,
        project: title,
        current: current["version_number"]
            .as_str()
            .unwrap_or(current_id)
            .to_string(),
        latest: latest["version_number"]
            .as_str()
            .unwrap_or(latest_id)
            .to_string(),
        download_url: url,
        download_name: filename,
        download_sha1: primary["hashes"]["sha1"].as_str().map(String::from),
    })
}

/// Download and install an update. Disabled mods stay disabled.
pub fn apply(game_dir: &Path, mc_version: &str, update: &ModUpdate) -> AppResult<PathBuf> {
    let manager = ModManager::new(game_dir);
    // Defence in depth: never let a remote filename escape mods/.
    crate::util::validate_component(&update.download_name)?;
    let mods_dir = manager.mods_dir(mc_version);
    std::fs::create_dir_all(&mods_dir)?;
    let target = mods_dir.join(&update.download_name);
    if target.exists() && target != update.file {
        return Err(AppError::Generic(format!(
            "Refusing to overwrite existing {}",
            target.display()
        )));
    }
    http::download_file(
        &update.download_url,
        &target,
        &update.download_name,
        update.download_sha1.as_deref(),
        3,
        true,
    )
    .map_err(AppError::Http)?;
    if update.file != target && update.file.exists() {
        std::fs::remove_file(&update.file)?;
    }
    if !update.enabled {
        let disabled = target.with_file_name(format!(
            "{}.disabled",
            target
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default()
        ));
        std::fs::rename(&target, &disabled)?;
        return Ok(disabled);
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(id: &str, number: &str, date: &str, filename: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "project_id": "P",
            "version_number": number,
            "date_published": date,
            "files": [{
                "primary": true,
                "filename": filename,
                "url": format!("https://cdn.example/{filename}"),
                "hashes": {"sha1": "abc", "sha512": "def"}
            }]
        })
    }

    #[test]
    fn newer_releases_plan_an_update() {
        let current = version("v1", "1.0.0", "2024-01-01T00:00:00Z", "mod-1.jar");
        let latest = version("v2", "2.0.0", "2024-02-01T00:00:00Z", "mod-2.jar");
        let update = plan(
            &latest,
            &current,
            PathBuf::from("mod-1.jar"),
            true,
            "Mod".into(),
        )
        .unwrap();
        assert_eq!(update.current, "1.0.0");
        assert_eq!(update.latest, "2.0.0");
        assert_eq!(update.download_name, "mod-2.jar");
        assert_eq!(update.download_sha1.as_deref(), Some("abc"));
    }

    #[test]
    fn same_or_older_releases_do_not_plan_an_update() {
        let current = version("v1", "1.0.0", "2024-02-01T00:00:00Z", "mod-1.jar");
        assert!(plan(&current, &current, PathBuf::new(), true, "Mod".into()).is_none());
        let older = version("v0", "0.9.0", "2024-01-01T00:00:00Z", "mod-0.jar");
        assert!(plan(&older, &current, PathBuf::new(), true, "Mod".into()).is_none());
        let no_file = serde_json::json!({"id": "v2", "files": []});
        assert!(plan(&no_file, &current, PathBuf::new(), true, "Mod".into()).is_none());
    }

    #[test]
    fn updates_never_switch_loaders() {
        let mut current = version("v1", "1.0.0", "2024-01-01T00:00:00Z", "mod-fabric-1.jar");
        current["loaders"] = serde_json::json!(["fabric"]);
        let mut latest = version("v2", "2.0.0", "2024-02-01T00:00:00Z", "mod-neoforge-2.jar");
        latest["loaders"] = serde_json::json!(["neoforge"]);
        assert!(plan(&latest, &current, PathBuf::new(), true, "Mod".into()).is_none());

        latest["loaders"] = serde_json::json!(["fabric", "quilt"]);
        assert!(plan(&latest, &current, PathBuf::new(), true, "Mod".into()).is_some());
    }

    #[test]
    fn traversal_filenames_never_plan_an_update() {
        let current = version("v1", "1.0.0", "2024-01-01T00:00:00Z", "mod-1.jar");
        for name in [
            "../evil.jar",
            "../../.config/autostart/x.jar",
            "a/b.jar",
            "",
        ] {
            let latest = version("v2", "2.0.0", "2024-02-01T00:00:00Z", name);
            assert!(
                plan(&latest, &current, PathBuf::new(), true, "Mod".into()).is_none(),
                "{name:?} must be rejected"
            );
        }
        let latest = version("v2", "2.0.0", "2024-02-01T00:00:00Z", "mod-2.jar");
        assert!(plan(&latest, &current, PathBuf::new(), true, "Mod".into()).is_some());
    }
}
