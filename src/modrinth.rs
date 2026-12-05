//! Modrinth API client — search, project info, versions, download.

use std::path::{Path, PathBuf};

use crate::http;

const MODRINTH_API: &str = "https://api.modrinth.com/v2";

fn api_base() -> String {
    std::env::var("MC_LAUNCHER_MODRINTH_API")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .unwrap_or_else(|| MODRINTH_API.to_string())
}
#[allow(dead_code)]
const LAUNCHER_NAME: &str = "hot-rs-launcher";
#[allow(dead_code)]
const LAUNCHER_VER: &str = env!("CARGO_PKG_VERSION");

/// Fetch and decode a Modrinth API response, returning failures instead of
/// terminating the process. Used by the TUI and by the CLI wrappers below.
pub fn api_get_result(path: &str, params: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in params {
        serializer.append_pair(k, v);
    }
    let qs = serializer.finish();

    let base = api_base();
    let url = if qs.is_empty() {
        format!("{base}{path}")
    } else {
        format!("{base}{path}?{qs}")
    };

    let (status, body) = http::http_get(&url).map_err(|e| format!("Modrinth API error: {e}"))?;
    if status != 200 {
        let hint = String::from_utf8_lossy(&body)
            .chars()
            .take(300)
            .collect::<String>();
        return Err(format!(
            "Modrinth API returned {status} for {path}: {}",
            hint.trim()
        ));
    }
    serde_json::from_slice(&body).map_err(|e| format!("Failed to parse Modrinth API response: {e}"))
}

fn api_get(path: &str, params: &[(&str, &str)]) -> serde_json::Value {
    api_get_result(path, params).unwrap_or_else(|e| crate::die!(e))
}

/// List all game versions from Modrinth.
pub fn list_game_versions() -> serde_json::Value {
    api_get("/tag/game_version", &[])
}

/// List all mod loaders from Modrinth.
pub fn list_loaders() -> Vec<String> {
    let data = api_get("/tag/loader", &[]);
    data.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

pub fn search_projects_result(
    query: &str,
    index: &str,
    limit: u32,
    offset: u32,
    facets: Option<&serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let mut params = vec![
        ("query".to_string(), query.to_string()),
        ("index".to_string(), index.to_string()),
        ("limit".to_string(), limit.to_string()),
        ("offset".to_string(), offset.to_string()),
    ];

    if let Some(f) = facets {
        params.push(("facets".to_string(), f.to_string()));
    }

    let str_params: Vec<(&str, &str)> = params
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    api_get_result("/search", &str_params)
}

/// Get a single project by slug or ID.
pub fn get_project_result(slug_or_id: &str) -> Result<serde_json::Value, String> {
    api_get_result(&format!("/project/{}", slug_or_id), &[])
}

/// Get versions for a project.
pub fn get_project_versions_result(
    slug_or_id: &str,
    loaders: Option<&[String]>,
    game_versions: Option<&[String]>,
) -> Result<serde_json::Value, String> {
    let mut params: Vec<(String, String)> = Vec::new();

    if let Some(l) = loaders {
        let json_str = serde_json::to_string(l).unwrap_or_default();
        params.push(("loaders".to_string(), json_str));
    }
    if let Some(gv) = game_versions {
        let json_str = serde_json::to_string(gv).unwrap_or_default();
        params.push(("game_versions".to_string(), json_str));
    }

    let str_params: Vec<(&str, &str)> = params
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    api_get_result(&format!("/project/{}/version", slug_or_id), &str_params)
}

/// Get a single version by ID.
#[allow(dead_code)]
pub fn get_version(version_id: &str) -> serde_json::Value {
    get_version_result(version_id).unwrap_or_else(|e| crate::die!(e))
}

pub fn get_version_result(version_id: &str) -> Result<serde_json::Value, String> {
    api_get_result(&format!("/version/{}", version_id), &[])
}

/// Get multiple versions by ID.
#[allow(dead_code)]
pub fn get_versions(version_ids: &[&str]) -> serde_json::Value {
    let json_str = serde_json::to_string(version_ids).unwrap_or_default();
    api_get("/versions", &[("ids", &json_str)])
}

/// Batch lookup of Modrinth projects by ID (`GET /projects?ids=[...]`).
/// Returns a map of project_id -> project object.
pub fn get_projects_batch(
    ids: &[String],
) -> Result<std::collections::HashMap<String, serde_json::Value>, String> {
    let mut map = std::collections::HashMap::new();
    for chunk in ids.chunks(100) {
        let ids_json = serde_json::to_string(chunk).unwrap_or_else(|_| "[]".into());
        let value = api_get_result("/projects", &[("ids", &ids_json)])?;
        for project in value.as_array().into_iter().flatten() {
            if let Some(id) = project["id"].as_str() {
                map.insert(id.to_string(), project.clone());
            }
        }
    }
    Ok(map)
}

/// Batch update lookup of Modrinth files by SHA-1 (`POST /version_files/update`).
/// Returns a map of lower-case hash -> newest compatible version object.
pub fn lookup_updates_by_sha1(
    hashes: &[String],
    loaders: &[String],
    game_versions: &[String],
) -> Result<std::collections::HashMap<String, serde_json::Value>, String> {
    let mut map = std::collections::HashMap::new();
    for chunk in hashes.chunks(100) {
        let body = serde_json::json!({
            "hashes": chunk,
            "algorithm": "sha1",
            "loaders": loaders,
            "game_versions": game_versions,
        });
        let (status, bytes) =
            http::http_post_json(&format!("{}/version_files/update", api_base()), &body)
                .map_err(|e| format!("Modrinth API error: {e}"))?;
        if status != 200 {
            return Err(format!(
                "Modrinth returned HTTP {status} for version_files/update"
            ));
        }
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| format!("Invalid response: {e}"))?;
        for (hash, version) in value.as_object().into_iter().flatten() {
            map.insert(hash.to_ascii_lowercase(), version.clone());
        }
    }
    Ok(map)
}

/// Batch lookup of Modrinth files by SHA-1 (POST /version_files).
/// Returns a map of lower-case hash -> version object.
pub fn lookup_files_by_sha1(
    hashes: &[String],
) -> Result<std::collections::HashMap<String, serde_json::Value>, String> {
    let mut map = std::collections::HashMap::new();
    for chunk in hashes.chunks(100) {
        let body = serde_json::json!({"hashes": chunk, "algorithm": "sha1"});
        let (status, bytes) = http::http_post_json(&format!("{}/version_files", api_base()), &body)
            .map_err(|e| format!("Modrinth API error: {e}"))?;
        if status != 200 {
            return Err(format!("Modrinth returned HTTP {status} for version_files"));
        }
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| format!("Invalid response: {e}"))?;
        for (hash, version) in value.as_object().into_iter().flatten() {
            map.insert(hash.to_ascii_lowercase(), version.clone());
        }
    }
    Ok(map)
}

/// The newest version of a project matching a loader and Minecraft version.
/// Modrinth returns versions newest first.
pub fn latest_compatible(
    project_id: &str,
    loaders: Option<&[String]>,
    mc_version: &str,
) -> Result<Option<serde_json::Value>, String> {
    let versions =
        get_project_versions_result(project_id, loaders, Some(&[mc_version.to_string()]))?;
    Ok(versions
        .as_array()
        .and_then(|versions| versions.first())
        .cloned())
}

/// Primary downloadable file of a version object.
pub fn primary_file(version: &serde_json::Value) -> Option<&serde_json::Value> {
    let files = version["files"].as_array()?;
    files
        .iter()
        .find(|file| file["primary"].as_bool().unwrap_or(false))
        .or_else(|| files.first())
}

/// Download files from a version object into a directory.
/// Returns paths to downloaded files.
pub fn download_version_files(
    version_data: &serde_json::Value,
    dest_dir: &Path,
    label: &str,
) -> crate::error::AppResult<Vec<PathBuf>> {
    let dest = dest_dir;
    std::fs::create_dir_all(dest)?;
    let mut paths = Vec::new();

    let files = version_data["files"].as_array();
    if files.is_none() {
        return Err("Mod version contains no downloadable files".into());
    }
    let files = files.unwrap();

    // Prefer primary files, then filter out sources/javadoc
    let primary_files: Vec<&serde_json::Value> = files
        .iter()
        .filter(|f| f["primary"].as_bool().unwrap_or(false))
        .collect();

    let selected: Vec<&serde_json::Value> = if !primary_files.is_empty() {
        primary_files
    } else {
        files
            .iter()
            .filter(|f| {
                let name = f["filename"].as_str().unwrap_or("");
                !name.ends_with("-sources.jar") && !name.ends_with("-javadoc.jar")
            })
            .collect()
    };

    let mut downloaded_names = std::collections::HashSet::new();

    for f in &selected {
        let filename = f["filename"].as_str().ok_or("Mod file has no filename")?;
        crate::util::validate_component(filename)?;
        let file_path = dest.join(filename);
        let url = f["url"].as_str().unwrap_or("");
        // Two different projects can publish the same filename. Overwriting
        // silently would leave a mod that looks installed but contains another
        // project's jar.
        if file_path.exists()
            && !crate::http::cached_file_valid(&file_path, f["hashes"]["sha1"].as_str())
        {
            return Err(format!(
                "{} already exists with different contents; move it aside or pick another version",
                file_path.display()
            )
            .into());
        }

        http::download_file(
            url,
            &file_path,
            if label.is_empty() { filename } else { label },
            f["hashes"]["sha1"].as_str(),
            3,
            true,
        )
        .map_err(crate::error::AppError::Http)?;
        paths.push(file_path);
        downloaded_names.insert(filename.to_string());
    }

    // Clean up stale sources/javadoc jars if a primary jar was downloaded
    if !downloaded_names.is_empty() {
        for suffix in &["-sources.jar", "-javadoc.jar"] {
            if let Ok(entries) = std::fs::read_dir(dest) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.ends_with(suffix) {
                        let base = format!("{}.jar", &name[..name.len() - suffix.len()]);
                        if downloaded_names.contains(&base) && entry.path().exists() {
                            std::fs::remove_file(entry.path()).ok();
                            crate::info!(
                                "Removed stale {} jar: {}",
                                &suffix[1..suffix.len() - 4],
                                name
                            );
                        }
                    }
                }
            }
        }
    }

    if paths.is_empty() {
        return Err("No installable mod files found".into());
    }
    Ok(paths)
}
