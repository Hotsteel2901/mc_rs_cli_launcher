//! Unified modpack inspection and import engine.
//!
//! Supports both Modrinth `.mrpack` archives and traditional `.zip` modpack
//! formats used across the Minecraft ecosystem:
//! - Modrinth (`modrinth.index.json`)
//! - CurseForge (`manifest.json` + `overrides/` + optional `modlist.html`)
//! - MCBBS (`mcbbs.packmeta` + `overrides/`)
//! - MultiMC / Prism Launcher (`mmc-pack.json` / `instance.cfg` + `.minecraft/`)
//! - HMCL (`modpack.json` + `minecraft/` or `overrides/`)
//! - Standalone bundled client `.zip` (`(.minecraft/)?versions/<id>/<id>.json` or `mods/*.jar`)

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use rayon::prelude::*;
use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::http::{self, BatchItem, BatchOptions, SourceMode};
use crate::instance::{
    sanitize_instance_id, InstanceManager, InstanceMarker, ModpackImport, PartialDir,
};
use crate::progress;
use crate::util;

const CURSEFORGE_API_BASE: &str = "https://api.curseforge.com";
const MCIM_CF_API_BASE: &str = "https://mod.mcimirror.top/curseforge";
const MCIM_CDN_HOST: &str = "https://mod.mcimirror.top";
const CURSETOOLS_API_BASE: &str = "https://api.curse.tools/v1/cf";
const CFWIDGET_API_BASE: &str = "https://api.cfwidget.com";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModpackFormat {
    Modrinth,
    CurseForge,
    Mcbbs,
    MultiMc,
    Hmcl,
    BundledZip,
}

impl ModpackFormat {
    pub fn code(self) -> &'static str {
        match self {
            Self::Modrinth => "modrinth",
            Self::CurseForge => "curseforge",
            Self::Mcbbs => "mcbbs",
            Self::MultiMc => "multimc",
            Self::Hmcl => "hmcl",
            Self::BundledZip => "zip",
        }
    }

    pub fn label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::Modrinth, false) => "Modrinth (.mrpack)",
            (Self::Modrinth, true) => "Modrinth 整合包",
            (Self::CurseForge, false) => "CurseForge (.zip)",
            (Self::CurseForge, true) => "CurseForge 整合包",
            (Self::Mcbbs, false) => "MCBBS (.zip)",
            (Self::Mcbbs, true) => "MCBBS 整合包",
            (Self::MultiMc, false) => "MultiMC / Prism (.zip)",
            (Self::MultiMc, true) => "MultiMC / Prism 整合包",
            (Self::Hmcl, false) => "HMCL (.zip)",
            (Self::Hmcl, true) => "HMCL 整合包",
            (Self::BundledZip, false) => "Bundled Client (.zip)",
            (Self::BundledZip, true) => "传统客户端整合包 (.zip)",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::Modrinth => "MRPACK",
            Self::CurseForge => "CURSEFORGE",
            Self::Mcbbs => "MCBBS",
            Self::MultiMc => "MULTIMC",
            Self::Hmcl => "HMCL",
            Self::BundledZip => "MODPACK ZIP",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ModpackSummary {
    pub format: ModpackFormat,
    pub name: String,
    pub version: Option<String>,
    pub author: Option<String>,
    pub mc_version: String,
    pub loader: Option<String>,
    pub loader_version: Option<String>,
    pub remote_files: usize,
    pub override_entries: usize,
    pub recommended_ram_mb: Option<u32>,
    #[serde(skip_serializing)]
    pub root_prefix: String,
}

#[derive(Clone, Debug)]
pub struct ModpackImportOptions {
    pub name: Option<String>,
    pub cf_api_key: Option<String>,
    pub manual_dir: Option<PathBuf>,
    pub threads: usize,
}

impl Default for ModpackImportOptions {
    fn default() -> Self {
        Self {
            name: None,
            cf_api_key: None,
            manual_dir: None,
            threads: 16,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct MissingModpackFile {
    pub project_id: u64,
    pub file_id: u64,
    pub file_name: Option<String>,
    pub target_dir: String,
    pub url: String,
    pub reason: String,
}

fn zip_error(error: zip::result::ZipError) -> AppError {
    AppError::Generic(format!("Archive error: {error}"))
}

fn read_zip_text(
    zip: &mut zip::ZipArchive<fs::File>,
    name: &str,
    max_bytes: u64,
) -> AppResult<String> {
    let mut entry = zip.by_name(name).map_err(zip_error)?;
    if entry.size() > max_bytes {
        return Err(AppError::Generic(format!(
            "Metadata file '{name}' in archive is unexpectedly large ({} bytes)",
            entry.size()
        )));
    }
    let mut text = String::new();
    entry.read_to_string(&mut text)?;
    // Strip UTF-8 BOM if present (common in CurseForge modlist.html / Windows zips).
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

/// Detect whether every non-macOS entry inside a ZIP lives under a single
/// wrapper folder (e.g. `PackName/manifest.json`), returning `"PackName/"` or `""`.
fn detect_root_prefix(names: &[String]) -> String {
    let mut top: Option<&str> = None;
    for raw in names {
        let name = raw.replace('\\', "/");
        if name.starts_with("__MACOSX/") || name.ends_with(".DS_Store") || name.is_empty() {
            continue;
        }
        let Some((first, _)) = raw.split_once('/') else {
            return String::new();
        };
        if first.is_empty() {
            return String::new();
        }
        match top {
            None => top = Some(first),
            Some(existing) if existing == first => {}
            Some(_) => return String::new(),
        }
    }
    // Don't strip standard modpack/minecraft directories as a wrapper folder.
    match top {
        Some(dir)
            if !matches!(
                dir.to_ascii_lowercase().as_str(),
                "overrides"
                    | "client-overrides"
                    | "server-overrides"
                    | ".minecraft"
                    | "minecraft"
                    | "mods"
                    | "versions"
                    | "config"
                    | "saves"
                    | "resourcepacks"
                    | "shaderpacks"
                    | "shaders"
            ) =>
        {
            format!("{dir}/")
        }
        _ => String::new(),
    }
}

fn strip_prefix_ci<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        return Some(path);
    }
    path.strip_prefix(prefix)
}

fn find_entry_ci(names: &[String], root_prefix: &str, target: &str) -> Option<String> {
    names.iter().find_map(|raw| {
        let rel = strip_prefix_ci(raw, root_prefix)?;
        rel.eq_ignore_ascii_case(target).then(|| raw.clone())
    })
}

/// Parse loader id strings like `"forge-47.4.20"`, `"fabric-0.16.5"`,
/// `"neoforge-21.1.72"`, `"quilt-0.26.0"`.
pub fn parse_loader_spec(spec: &str) -> Option<(String, Option<String>)> {
    let raw = spec.trim();
    if raw.is_empty() {
        return None;
    }
    let lower = raw.to_ascii_lowercase();
    for (prefix, loader) in [
        ("neoforge-", "neoforge"),
        ("fabric-", "fabric"),
        ("fabric-loader-", "fabric"),
        ("quilt-", "quilt"),
        ("quilt-loader-", "quilt"),
        ("forge-", "forge"),
    ] {
        if lower.starts_with(prefix) {
            let ver = raw[prefix.len()..].trim();
            return Some((
                loader.to_string(),
                (!ver.is_empty()).then(|| ver.to_string()),
            ));
        }
    }
    match lower.as_str() {
        "fabric" | "quilt" | "forge" | "neoforge" => Some((lower, None)),
        _ => None,
    }
}

/// Inspect a `.mrpack` or traditional `.zip` modpack without extracting it.
pub fn inspect_modpack(archive: &Path) -> AppResult<ModpackSummary> {
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file).map_err(zip_error)?;
    let mut names = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            names.push(entry.name().replace('\\', "/"));
        }
    }
    let root_prefix = detect_root_prefix(&names);
    let fallback_name = archive
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "modpack".into());

    // 1. Modrinth (.mrpack / modrinth.index.json)
    if let Some(entry_name) = find_entry_ci(&names, &root_prefix, "modrinth.index.json") {
        let text = read_zip_text(&mut zip, &entry_name, 16 * 1024 * 1024)?;
        let index: serde_json::Value = serde_json::from_str(&text)?;
        if index["formatVersion"].as_u64() != Some(1) {
            return Err(AppError::Generic(
                "Unsupported Modrinth modpack format (expected formatVersion 1)".into(),
            ));
        }
        let mc_version = index["dependencies"]["minecraft"]
            .as_str()
            .ok_or_else(|| {
                AppError::Generic("Modpack does not declare a Minecraft version".into())
            })?
            .to_string();
        let (loader, loader_version) = parse_modrinth_loader(&index);
        let name = index["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| index["versionId"].as_str())
            .unwrap_or(&fallback_name)
            .to_string();
        let version = index["versionId"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(String::from);
        let remote_files = index["files"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter(|e| e["env"]["client"].as_str() != Some("unsupported"))
                    .count()
            })
            .unwrap_or(0);
        let override_entries =
            count_prefixed_files(&names, &root_prefix, &["overrides/", "client-overrides/"]);
        return Ok(ModpackSummary {
            format: ModpackFormat::Modrinth,
            name,
            version,
            author: None,
            mc_version,
            loader,
            loader_version,
            remote_files,
            override_entries,
            recommended_ram_mb: None,
            root_prefix,
        });
    }

    // 2. CurseForge (manifest.json)
    if let Some(entry_name) = find_entry_ci(&names, &root_prefix, "manifest.json") {
        if let Ok(text) = read_zip_text(&mut zip, &entry_name, 16 * 1024 * 1024) {
            if let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text) {
                let is_cf = manifest["manifestType"].as_str() == Some("minecraftModpack")
                    || manifest["minecraft"]["version"].is_string();
                if is_cf {
                    let mc_version = manifest["minecraft"]["version"]
                        .as_str()
                        .ok_or_else(|| {
                            AppError::Generic(
                                "CurseForge manifest.json does not declare minecraft.version"
                                    .into(),
                            )
                        })?
                        .trim()
                        .to_string();
                    let (loader, loader_version) = parse_curseforge_loader(&manifest);
                    let overrides_dir = manifest["overrides"]
                        .as_str()
                        .map(|s| s.trim().trim_matches('/'))
                        .filter(|s| !s.is_empty())
                        .unwrap_or("overrides");
                    let overrides_prefix = format!("{overrides_dir}/");
                    let override_entries = count_prefixed_files(
                        &names,
                        &root_prefix,
                        &[overrides_prefix.as_str(), "client-overrides/"],
                    );
                    let remote_files = manifest["files"].as_array().map(|a| a.len()).unwrap_or(0);
                    let recommended_ram_mb = manifest["minecraft"]["recommendedRam"]
                        .as_u64()
                        .filter(|&v| v >= util::MIN_RAM_MB as u64)
                        .map(|v| (v as u32).clamp(util::MIN_RAM_MB, util::MAX_RAM_MB));
                    let name = manifest["name"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&fallback_name)
                        .trim()
                        .to_string();
                    let version = manifest["version"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| s.trim().to_string());
                    let author = manifest["author"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| s.trim().to_string());
                    return Ok(ModpackSummary {
                        format: ModpackFormat::CurseForge,
                        name,
                        version,
                        author,
                        mc_version,
                        loader,
                        loader_version,
                        remote_files,
                        override_entries,
                        recommended_ram_mb,
                        root_prefix,
                    });
                }
            }
        }
    }

    // 3. MCBBS (mcbbs.packmeta)
    if let Some(entry_name) = find_entry_ci(&names, &root_prefix, "mcbbs.packmeta") {
        let text = read_zip_text(&mut zip, &entry_name, 16 * 1024 * 1024)?;
        let meta: serde_json::Value = serde_json::from_str(&text)?;
        let (mc_version, loader, loader_version) = parse_mcbbs_addons(&meta)?;
        let name = meta["name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&fallback_name)
            .trim()
            .to_string();
        let version = meta["version"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string());
        let author = meta["author"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string());
        let remote_files = meta["files"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter(|f| f["projectID"].is_u64() && f["fileID"].is_u64())
                    .count()
            })
            .unwrap_or(0);
        let override_entries = count_prefixed_files(&names, &root_prefix, &["overrides/"]);
        let recommended_ram_mb = meta["launchInfo"]["minMemory"]
            .as_u64()
            .filter(|&v| v >= util::MIN_RAM_MB as u64)
            .map(|v| (v as u32).clamp(util::MIN_RAM_MB, util::MAX_RAM_MB));
        return Ok(ModpackSummary {
            format: ModpackFormat::Mcbbs,
            name,
            version,
            author,
            mc_version,
            loader,
            loader_version,
            remote_files,
            override_entries,
            recommended_ram_mb,
            root_prefix,
        });
    }

    // 4. MultiMC / Prism Launcher (mmc-pack.json and/or instance.cfg)
    let mmc_pack = find_entry_ci(&names, &root_prefix, "mmc-pack.json");
    let instance_cfg = find_entry_ci(&names, &root_prefix, "instance.cfg");
    if mmc_pack.is_some() || instance_cfg.is_some() {
        let mut mc_version = None;
        let mut loader = None;
        let mut loader_version = None;
        if let Some(entry_name) = mmc_pack {
            let text = read_zip_text(&mut zip, &entry_name, 4 * 1024 * 1024)?;
            let parsed: serde_json::Value = serde_json::from_str(&text)?;
            for comp in parsed["components"].as_array().into_iter().flatten() {
                let uid = comp["uid"].as_str().unwrap_or("");
                let ver = comp["version"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                match uid {
                    "net.minecraft" => mc_version = ver.map(String::from),
                    "net.minecraftforge" => {
                        loader = Some("forge".into());
                        loader_version = ver.map(String::from);
                    }
                    "net.neoforged" => {
                        loader = Some("neoforge".into());
                        loader_version = ver.map(String::from);
                    }
                    "net.fabricmc.fabric-loader" => {
                        loader = Some("fabric".into());
                        loader_version = ver.map(String::from);
                    }
                    "org.quiltmc.quilt-loader" => {
                        loader = Some("quilt".into());
                        loader_version = ver.map(String::from);
                    }
                    _ => {}
                }
            }
        }
        let mut cfg_name = None;
        let mut cfg_ram = None;
        if let Some(entry_name) = instance_cfg {
            if let Ok(text) = read_zip_text(&mut zip, &entry_name, 1024 * 1024) {
                let props = parse_ini_kv(&text);
                cfg_name = props.get("name").cloned().filter(|s| !s.is_empty());
                cfg_ram = props
                    .get("MaxMemAlloc")
                    .and_then(|v| v.parse::<u32>().ok())
                    .filter(|&v| v >= util::MIN_RAM_MB)
                    .map(|v| v.clamp(util::MIN_RAM_MB, util::MAX_RAM_MB));
                if mc_version.is_none() {
                    mc_version = props
                        .get("IntendedVersion")
                        .cloned()
                        .filter(|s| !s.is_empty());
                }
            }
        }
        let mc_version = mc_version.ok_or_else(|| {
            AppError::Generic("MultiMC/Prism archive does not declare a Minecraft version".into())
        })?;
        let override_entries =
            count_prefixed_files(&names, &root_prefix, &[".minecraft/", "minecraft/"]);
        return Ok(ModpackSummary {
            format: ModpackFormat::MultiMc,
            name: cfg_name.unwrap_or(fallback_name),
            version: None,
            author: None,
            mc_version,
            loader,
            loader_version,
            remote_files: 0,
            override_entries,
            recommended_ram_mb: cfg_ram,
            root_prefix,
        });
    }

    // 5. HMCL legacy modpack (modpack.json)
    if let Some(entry_name) = find_entry_ci(&names, &root_prefix, "modpack.json") {
        let text = read_zip_text(&mut zip, &entry_name, 4 * 1024 * 1024)?;
        let meta: serde_json::Value = serde_json::from_str(&text)?;
        let mc_version = meta["gameVersion"]
            .as_str()
            .or_else(|| meta["minecraftVersion"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| {
                detect_version_from_zip_versions(&mut zip, &names, &root_prefix).map(|v| v.0)
            })
            .ok_or_else(|| {
                AppError::Generic("HMCL modpack.json does not declare gameVersion".into())
            })?;
        let (_, loader, loader_version) = detect_version_from_zip_versions(
            &mut zip,
            &names,
            &root_prefix,
        )
        .unwrap_or((mc_version.clone(), None, None));
        let override_entries =
            count_prefixed_files(&names, &root_prefix, &["minecraft/", "overrides/"]);
        return Ok(ModpackSummary {
            format: ModpackFormat::Hmcl,
            name: meta["name"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&fallback_name)
                .trim()
                .to_string(),
            version: meta["version"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string()),
            author: meta["author"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string()),
            mc_version,
            loader,
            loader_version,
            remote_files: 0,
            override_entries,
            recommended_ram_mb: None,
            root_prefix,
        });
    }

    // 6. Bundled standalone client `.zip` ("懒人包") containing versions/<id>/<id>.json
    if let Some((mc_version, loader, loader_version)) =
        detect_version_from_zip_versions(&mut zip, &names, &root_prefix)
    {
        let content_prefixes = [".minecraft/", "minecraft/", "overrides/", ""];
        let override_entries = names
            .iter()
            .filter(|n| {
                !n.ends_with('/')
                    && !n.starts_with("__MACOSX/")
                    && strip_prefix_ci(n, &root_prefix).is_some_and(|rel| {
                        content_prefixes
                            .iter()
                            .any(|p| rel.strip_prefix(p).is_some_and(is_client_content_path))
                    })
            })
            .count();
        return Ok(ModpackSummary {
            format: ModpackFormat::BundledZip,
            name: fallback_name,
            version: None,
            author: None,
            mc_version,
            loader,
            loader_version,
            remote_files: 0,
            override_entries,
            recommended_ram_mb: None,
            root_prefix,
        });
    }

    Err(AppError::Generic(
        "Archive is not a recognized modpack (.mrpack, CurseForge, MCBBS, MultiMC/Prism, HMCL, or bundled client .zip)".into(),
    ))
}

/// Import a Modrinth `.mrpack` or traditional `.zip` modpack as a new isolated instance.
pub fn import_modpack(
    game_dir: &Path,
    archive: &Path,
    options: &ModpackImportOptions,
) -> AppResult<ModpackImport> {
    let summary = inspect_modpack(archive)?;
    match summary.format {
        ModpackFormat::Modrinth => import_modrinth(game_dir, archive, &summary, options),
        ModpackFormat::CurseForge => import_curseforge(game_dir, archive, &summary, options),
        ModpackFormat::Mcbbs => import_mcbbs(game_dir, archive, &summary, options),
        ModpackFormat::MultiMc => import_multimc(game_dir, archive, &summary, options),
        ModpackFormat::Hmcl => import_hmcl(game_dir, archive, &summary, options),
        ModpackFormat::BundledZip => import_bundled_zip(game_dir, archive, &summary, options),
    }
}

fn parse_modrinth_loader(index: &serde_json::Value) -> (Option<String>, Option<String>) {
    let loader = [
        ("fabric-loader", "fabric"),
        ("quilt-loader", "quilt"),
        ("forge", "forge"),
        ("neoforge", "neoforge"),
    ]
    .iter()
    .find(|(key, _)| index["dependencies"][*key].is_string())
    .map(|(_, loader)| (*loader).to_string());
    let loader_version = loader.as_deref().and_then(|loader| {
        let key = match loader {
            "fabric" => "fabric-loader",
            "quilt" => "quilt-loader",
            other => other,
        };
        index["dependencies"][key].as_str().map(String::from)
    });
    (loader, loader_version)
}

fn parse_curseforge_loader(manifest: &serde_json::Value) -> (Option<String>, Option<String>) {
    let Some(loaders) = manifest["minecraft"]["modLoaders"].as_array() else {
        return (None, None);
    };
    let chosen = loaders
        .iter()
        .find(|entry| entry["primary"].as_bool() == Some(true))
        .or_else(|| loaders.first());
    chosen
        .and_then(|entry| entry["id"].as_str())
        .and_then(parse_loader_spec)
        .map(|(l, v)| (Some(l), v))
        .unwrap_or((None, None))
}

fn parse_mcbbs_addons(
    meta: &serde_json::Value,
) -> AppResult<(String, Option<String>, Option<String>)> {
    let mut mc = None;
    let mut loader = None;
    let mut loader_version = None;
    for addon in meta["addons"].as_array().into_iter().flatten() {
        let id = addon["id"].as_str().unwrap_or("").to_ascii_lowercase();
        let ver = addon["version"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        match id.as_str() {
            "game" | "minecraft" => mc = ver,
            "fabric" | "quilt" | "forge" | "neoforge" => {
                loader = Some(id);
                loader_version = ver;
            }
            _ => {}
        }
    }
    let mc = mc.ok_or_else(|| {
        AppError::Generic("MCBBS packmeta does not declare a game (Minecraft) addon".into())
    })?;
    Ok((mc, loader, loader_version))
}

fn count_prefixed_files(names: &[String], root_prefix: &str, prefixes: &[&str]) -> usize {
    names
        .iter()
        .filter(|raw| {
            !raw.ends_with('/')
                && !raw.starts_with("__MACOSX/")
                && strip_prefix_ci(raw, root_prefix).is_some_and(|rel| {
                    prefixes
                        .iter()
                        .any(|p| rel.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
                })
        })
        .count()
}

fn parse_ini_kv(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

fn is_client_content_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    for dir in [
        "mods/",
        "config/",
        "defaultconfigs/",
        "configureddefaults/",
        "resourcepacks/",
        "shaderpacks/",
        "saves/",
        "datapacks/",
        "kubejs/",
        "scripts/",
        "modernfix/",
        "schematics/",
    ] {
        if lower.starts_with(dir) {
            return true;
        }
    }
    matches!(
        lower.as_str(),
        "options.txt" | "optionsof.txt" | "servers.dat" | "optionsshaders.txt"
    )
}

/// Inspect `versions/<id>/<id>.json` inside a bundled `.zip` to detect base MC
/// version and loader.
fn detect_version_from_zip_versions(
    zip: &mut zip::ZipArchive<fs::File>,
    names: &[String],
    root_prefix: &str,
) -> Option<(String, Option<String>, Option<String>)> {
    let candidate = names.iter().find_map(|raw| {
        let rel = strip_prefix_ci(raw, root_prefix)?;
        let after = rel
            .strip_prefix(".minecraft/versions/")
            .or_else(|| rel.strip_prefix("minecraft/versions/"))
            .or_else(|| rel.strip_prefix("versions/"))?;
        let (folder, file) = after.split_once('/')?;
        if !file.contains('/') && file == format!("{folder}.json") {
            Some(raw.clone())
        } else {
            None
        }
    })?;
    let text = read_zip_text(zip, &candidate, 8 * 1024 * 1024).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let id = json["id"].as_str().unwrap_or("").trim();
    let inherits = json["inheritsFrom"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut mc = inherits.map(String::from);
    let mut loader = None;
    let mut loader_version = None;

    // Inspect HMCL `patches` array if present (HMCL embeds version JSON with patches).
    if let Some(patches) = json["patches"].as_array() {
        for patch in patches {
            let pid = patch["id"].as_str().unwrap_or("").to_ascii_lowercase();
            let pver = patch["version"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match pid.as_str() {
                "game" => {
                    if let Some(v) = pver {
                        mc = Some(v.to_string());
                    }
                }
                "forge" | "neoforge" | "fabric" | "quilt" => {
                    loader = Some(pid);
                    loader_version = pver.map(String::from);
                }
                _ => {}
            }
        }
    }

    if mc.is_none() && !id.is_empty() {
        // Extract leading MC version token like `1.20.1` from `1.20.1-forge-47.4.0`.
        if let Some(m) = regex::Regex::new(r"\b(\d+\.\d+(?:\.\d+)?)\b")
            .ok()
            .and_then(|re| re.find(id))
        {
            mc = Some(m.as_str().to_string());
        } else if util::validate_component(id).is_ok() {
            mc = Some(id.to_string());
        }
    }
    if loader.is_none() {
        let lower_id = id.to_ascii_lowercase();
        let libs_text = json["libraries"].to_string().to_ascii_lowercase();
        if lower_id.contains("neoforge") || libs_text.contains("net.neoforged") {
            loader = Some("neoforge".into());
        } else if lower_id.contains("forge") || libs_text.contains("net.minecraftforge") {
            loader = Some("forge".into());
        } else if lower_id.contains("quilt") || libs_text.contains("org.quiltmc") {
            loader = Some("quilt".into());
        } else if lower_id.contains("fabric") || libs_text.contains("net.fabricmc") {
            loader = Some("fabric".into());
        }
    }
    let mc = mc?;
    util::validate_component(&mc).ok()?;
    Some((mc, loader, loader_version))
}

fn clamp_recommended_ram(raw: Option<u32>) -> Option<u32> {
    let mb = raw?;
    let clamped = mb.clamp(util::MIN_RAM_MB, util::MAX_RAM_MB);
    if let Some(host_mb) = util::system_memory_mb() {
        // Never blindly assign more than 75% of physical RAM on a smaller machine.
        let safe_max = ((host_mb as f64) * 0.75) as u32;
        if safe_max >= util::MIN_RAM_MB {
            return Some(clamped.min(safe_max).max(util::MIN_RAM_MB));
        }
    }
    Some(clamped)
}

fn prepare_instance_dir(
    manager: &InstanceManager,
    requested_name: Option<&str>,
    pack_name: &str,
    mc_version: &str,
) -> AppResult<(String, PathBuf, PartialDir)> {
    util::validate_component(mc_version)?;
    let id = sanitize_instance_id(requested_name.unwrap_or(pack_name));
    let dir = manager.instance_dir(&id)?;
    if dir.exists() {
        return Err(AppError::Generic(format!(
            "Instance '{id}' already exists; choose another name with --name"
        )));
    }
    fs::create_dir_all(&dir)?;
    let guard = PartialDir::new(&dir);
    Ok((id, dir, guard))
}

fn fetch_base_version_clean(
    manager: &InstanceManager,
    mc_version: &str,
) -> AppResult<serde_json::Value> {
    let base_dir = manager.versions_dir().join(mc_version);
    let base_dir_existed = base_dir.exists();
    let base_json = manager.base_version_json(mc_version)?;
    if !base_dir_existed {
        let _ = fs::remove_dir_all(&base_dir);
    }
    Ok(base_json)
}

#[allow(clippy::too_many_arguments)]
fn finalize_instance(
    dir: &Path,
    id: &str,
    base_json: serde_json::Value,
    summary: &ModpackSummary,
    extra_jvm_args: Option<String>,
    extra_notes: Option<String>,
    guard: PartialDir,
) -> AppResult<Option<u32>> {
    let mut instance_json = base_json;
    instance_json["id"] = serde_json::json!(id);
    util::atomic_write(
        &dir.join(format!("{id}.json")),
        &serde_json::to_vec_pretty(&instance_json)?,
    )?;
    let ram_mb = clamp_recommended_ram(summary.recommended_ram_mb);
    InstanceMarker {
        base: Some(summary.mc_version.clone()),
        loader: summary.loader.clone(),
        loader_version: summary.loader_version.clone(),
        name: Some(summary.name.clone()),
        pack: Some(summary.format.code().into()),
        ram_mb,
        jvm_args: extra_jvm_args,
        notes: extra_notes,
        ..InstanceMarker::default()
    }
    .write(dir)?;
    guard.keep();
    Ok(ram_mb)
}

// ─── Modrinth (.mrpack) ────────────────────────────────────────────

fn import_modrinth(
    game_dir: &Path,
    archive: &Path,
    summary: &ModpackSummary,
    options: &ModpackImportOptions,
) -> AppResult<ModpackImport> {
    let manager = InstanceManager::new(game_dir);
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file).map_err(zip_error)?;
    let mut names = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            names.push(entry.name().replace('\\', "/"));
        }
    }
    let index_name = find_entry_ci(&names, &summary.root_prefix, "modrinth.index.json")
        .ok_or_else(|| AppError::Generic("Archive missing modrinth.index.json".into()))?;
    let index: serde_json::Value =
        serde_json::from_str(&read_zip_text(&mut zip, &index_name, 16 * 1024 * 1024)?)?;

    let (id, dir, guard) = prepare_instance_dir(
        &manager,
        options.name.as_deref(),
        &summary.name,
        &summary.mc_version,
    )?;

    let root_prefix = summary.root_prefix.clone();
    let overrides =
        util::extract_zip_entries(&mut zip, &dir, util::ZipLimits::default(), |name| {
            let rel = strip_prefix_ci(name, &root_prefix)?;
            ["overrides/", "client-overrides/"]
                .iter()
                .find_map(|prefix| rel.strip_prefix(prefix).map(str::to_string))
                .filter(|relative| !relative.is_empty())
        })?;
    drop(zip);

    let base_json = fetch_base_version_clean(&manager, &summary.mc_version)?;

    let mut files = 0usize;
    let mut batch_items = Vec::new();
    for entry in index["files"].as_array().into_iter().flatten() {
        if entry["env"]["client"].as_str() == Some("unsupported") {
            continue;
        }
        let Some(relative) = entry["path"].as_str() else {
            continue;
        };
        let target = util::safe_join(&dir, relative)?;
        if target.exists() {
            files += 1;
            continue;
        }
        let urls: Vec<String> = entry["downloads"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().filter(|s| !s.is_empty()).map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let Some(primary_url) = urls.first().cloned() else {
            continue;
        };
        let fallback_urls = urls.into_iter().skip(1).collect();
        let label = target
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        batch_items.push(BatchItem {
            url: primary_url,
            fallback_urls,
            dest: target,
            label,
            sha1: entry["hashes"]["sha1"].as_str().map(String::from),
            expected_size: entry["fileSize"].as_u64(),
        });
        files += 1;
    }
    if !batch_items.is_empty() {
        http::download_batch(
            batch_items,
            BatchOptions::new("Modpack files", options.threads.max(1)),
        )
        .map_err(AppError::Http)?;
    }

    let ram = finalize_instance(&dir, &id, base_json, summary, None, None, guard)?;
    Ok(ModpackImport {
        id,
        base: summary.mc_version.clone(),
        loader: summary.loader.clone(),
        loader_version: summary.loader_version.clone(),
        format: summary.format.code().into(),
        files,
        overrides,
        recommended_ram_mb: ram,
        missing_files: Vec::new(),
    })
}

// ─── CurseForge (.zip) & MCBBS (.zip) ──────────────────────────────

#[derive(Clone, Debug)]
struct CfManifestEntry {
    project_id: u64,
    file_id: u64,
    required: bool,
    html_category: Option<String>,
    html_url: Option<String>,
}

#[derive(Clone, Debug)]
struct CfResolvedFile {
    project_id: u64,
    file_id: u64,
    file_name: String,
    download_url: Option<String>,
    sha1: Option<String>,
    file_length: Option<u64>,
    class_id: Option<u64>,
    website_url: Option<String>,
}

fn parse_modlist_html(html: &str) -> Vec<(String, Option<String>)> {
    let Ok(re) = regex::Regex::new(r#"href="([^"]+)""#) else {
        return Vec::new();
    };
    re.captures_iter(html)
        .filter_map(|cap| cap.get(1).map(|m| m.as_str().to_string()))
        .map(|url| {
            let category = url.split('/').nth(4).map(|s| s.to_ascii_lowercase());
            (url, category)
        })
        .collect()
}

fn percent_encode_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 8);
    for byte in name.as_bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b'~');
        if keep {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

fn forgecdn_urls(
    file_id: u64,
    file_name: &str,
    api_url: Option<&str>,
    prefer_mcim: bool,
) -> Vec<String> {
    let encoded = percent_encode_filename(file_name);
    let major = file_id / 1000;
    let minor = file_id % 1000;
    let mcim = format!("{MCIM_CDN_HOST}/files/{major}/{minor}/{encoded}");
    let edge = format!("https://edge.forgecdn.net/files/{major}/{minor}/{encoded}");
    let media = format!("https://mediafilez.forgecdn.net/files/{major}/{minor}/{encoded}");
    let mut urls = Vec::new();
    let mut push_unique = |candidate: String| {
        if !candidate.is_empty() && !urls.contains(&candidate) {
            urls.push(candidate);
        }
    };

    if let Some(raw) = api_url.filter(|s| !s.trim().is_empty()) {
        // When MC_LAUNCHER_CF_API_BASE is set (e.g. local mock server tests),
        // keep the exact API-provided downloadUrl first!
        if std::env::var("MC_LAUNCHER_CF_API_BASE").is_ok() {
            push_unique(raw.to_string());
            return urls;
        }
        if prefer_mcim {
            if let Ok(parsed) = url::Url::parse(raw) {
                if parsed
                    .host_str()
                    .is_some_and(|h| h.ends_with("forgecdn.net"))
                {
                    let rewritten = format!("{MCIM_CDN_HOST}{}", parsed.path());
                    push_unique(rewritten);
                }
            }
            push_unique(mcim);
            push_unique(raw.to_string());
            push_unique(media);
            push_unique(edge);
        } else {
            push_unique(raw.to_string());
            push_unique(media);
            push_unique(edge);
        }
    } else if prefer_mcim {
        push_unique(mcim);
        push_unique(media);
        push_unique(edge);
    } else {
        push_unique(media);
        push_unique(edge);
    }
    urls
}

fn resolve_cf_api_key(explicit: Option<&str>) -> Option<String> {
    explicit
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| {
            std::env::var("MC_LAUNCHER_CF_API_KEY")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        })
        .or_else(|| {
            std::env::var("CURSEFORGE_API_KEY")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        })
}

fn parse_cf_file_json(item: &serde_json::Value) -> Option<CfResolvedFile> {
    let file_id = item["id"].as_u64()?;
    let project_id = item["modId"].as_u64().unwrap_or(0);
    let file_name = item["fileName"].as_str()?.trim().to_string();
    if file_name.is_empty() {
        return None;
    }
    let sha1 = item["hashes"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|h| h["algo"].as_u64() == Some(1))
                .and_then(|h| h["value"].as_str())
        })
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s.len() == 40);
    let download_url = item["downloadUrl"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    let file_length = item["fileLength"].as_u64().filter(|&n| n > 0);
    Some(CfResolvedFile {
        project_id,
        file_id,
        file_name,
        download_url,
        sha1,
        file_length,
        class_id: None,
        website_url: None,
    })
}

fn post_cf_batch(
    base_url: &str,
    path: &str,
    payload: &serde_json::Value,
    api_key: Option<&str>,
) -> Result<Vec<serde_json::Value>, String> {
    let url = format!("{}{path}", base_url.trim_end_matches('/'));
    let mut headers = vec![("Accept", "application/json")];
    if let Some(key) = api_key {
        headers.push(("x-api-key", key));
    }
    let (status, body) =
        http::http_request_no_mirror("POST", &url, None, Some(payload), Some(&headers), 20, 3)?;
    if !(200..=299).contains(&status) {
        return Err(format!("HTTP {status} from {url}"));
    }
    let parsed: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| format!("Invalid JSON from {url}: {e}"))?;
    Ok(parsed["data"].as_array().cloned().unwrap_or_default())
}

/// Fetch file metadata in adaptive chunks (automatically splitting a chunk if
/// a proxy returns 5xx on a large batch).
fn fetch_cf_files_batched(
    base_url: &str,
    file_ids: &[u64],
    api_key: Option<&str>,
    initial_chunk: usize,
    resolved: &mut HashMap<u64, CfResolvedFile>,
    total_count: usize,
) {
    let mut pending: Vec<Vec<u64>> = file_ids
        .chunks(initial_chunk.max(1))
        .map(|c| c.to_vec())
        .collect();
    let mut idx = 0;
    while idx < pending.len() {
        if progress::is_cancelled() {
            return;
        }
        let chunk = pending[idx].clone();
        idx += 1;
        let payload = serde_json::json!({ "fileIds": chunk });
        match post_cf_batch(base_url, "/v1/mods/files", &payload, api_key) {
            Ok(items) => {
                for item in items {
                    if let Some(file) = parse_cf_file_json(&item) {
                        resolved.insert(file.file_id, file);
                    }
                }
                progress::batch(progress::BatchEvent {
                    label: "Resolving CurseForge files".into(),
                    done_files: resolved.len().min(total_count),
                    total_files: total_count,
                    done_bytes: 0,
                    total_bytes: 0,
                    active_workers: 1,
                    source: http::source_label_for_url(base_url).into(),
                    chunked: false,
                    retries: 0,
                });
            }
            Err(_) if chunk.len() > 8 => {
                let mid = chunk.len() / 2;
                pending.push(chunk[..mid].to_vec());
                pending.push(chunk[mid..].to_vec());
            }
            Err(_) => {}
        }
    }
}

fn fetch_cf_mods_batched(
    base_url: &str,
    mod_ids: &[u64],
    api_key: Option<&str>,
    initial_chunk: usize,
) -> HashMap<u64, (Option<u64>, Option<String>)> {
    let mut out = HashMap::new();
    let mut pending: Vec<Vec<u64>> = mod_ids
        .chunks(initial_chunk.max(1))
        .map(|c| c.to_vec())
        .collect();
    let mut idx = 0;
    while idx < pending.len() {
        if progress::is_cancelled() {
            return out;
        }
        let chunk = pending[idx].clone();
        idx += 1;
        let payload = serde_json::json!({ "modIds": chunk });
        match post_cf_batch(base_url, "/v1/mods", &payload, api_key) {
            Ok(items) => {
                for item in items {
                    if let Some(id) = item["id"].as_u64() {
                        let class_id = item["classId"].as_u64();
                        let url = item["links"]["websiteUrl"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(String::from);
                        out.insert(id, (class_id, url));
                    }
                }
            }
            Err(_) if chunk.len() > 8 => {
                let mid = chunk.len() / 2;
                pending.push(chunk[..mid].to_vec());
                pending.push(chunk[mid..].to_vec());
            }
            Err(_) => {}
        }
    }
    out
}

fn fetch_cf_single_fallback(project_id: u64, file_id: u64) -> Option<CfResolvedFile> {
    // 1. Try api.curse.tools single-file endpoint (full CurseForge schema + SHA-1).
    let ct_url = format!("{CURSETOOLS_API_BASE}/mods/{project_id}/files/{file_id}");
    if let Ok((200, body)) = http::http_request_no_mirror(
        "GET",
        &ct_url,
        None,
        None,
        Some(&[("Accept", "application/json")]),
        12,
        1,
    ) {
        if let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&body) {
            if let Some(file) = parse_cf_file_json(&parsed["data"]) {
                return Some(file);
            }
        }
    }

    // 2. Fall back to api.cfwidget.com project endpoint (returns file name + filesize + type).
    let cw_url = format!("{CFWIDGET_API_BASE}/{project_id}");
    if let Ok((200, body)) = http::http_request_no_mirror(
        "GET",
        &cw_url,
        None,
        None,
        Some(&[("Accept", "application/json")]),
        12,
        1,
    ) {
        if let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&body) {
            let class_id = match parsed["type"].as_str().unwrap_or("") {
                "Resource Packs" => Some(12),
                "Shaders" | "Customization" => Some(6552),
                "Data Packs" => Some(6945),
                "Mods" => Some(6),
                _ => None,
            };
            let website_url = parsed["urls"]["curseforge"].as_str().map(String::from);
            if let Some(files) = parsed["files"].as_array() {
                if let Some(matched) = files.iter().find(|f| f["id"].as_u64() == Some(file_id)) {
                    let file_name = matched["name"]
                        .as_str()
                        .or_else(|| matched["display"].as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)?;
                    let file_length = matched["filesize"].as_u64().filter(|&n| n > 0);
                    return Some(CfResolvedFile {
                        project_id,
                        file_id,
                        file_name,
                        download_url: None,
                        sha1: None,
                        file_length,
                        class_id,
                        website_url,
                    });
                }
            }
        }
    }
    None
}

fn resolve_curseforge_files(
    entries: &[CfManifestEntry],
    explicit_api_key: Option<&str>,
) -> HashMap<u64, CfResolvedFile> {
    let mut resolved: HashMap<u64, CfResolvedFile> = HashMap::new();
    if entries.is_empty() {
        return resolved;
    }

    let file_ids: Vec<u64> = entries.iter().map(|e| e.file_id).collect();
    let custom_base = std::env::var("MC_LAUNCHER_CF_API_BASE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let api_key = resolve_cf_api_key(explicit_api_key);
    let allow_mcim = http::source_mode() != SourceMode::Official;

    let mut active_batch_base: Option<(String, Option<String>, usize)> = None;
    if let Some(base) = custom_base {
        fetch_cf_files_batched(
            &base,
            &file_ids,
            api_key.as_deref(),
            100,
            &mut resolved,
            file_ids.len(),
        );
        active_batch_base = Some((base, api_key.clone(), 100));
    } else {
        if let Some(key) = api_key.as_deref() {
            fetch_cf_files_batched(
                CURSEFORGE_API_BASE,
                &file_ids,
                Some(key),
                100,
                &mut resolved,
                file_ids.len(),
            );
            active_batch_base = Some((CURSEFORGE_API_BASE.into(), Some(key.into()), 100));
        }
        if allow_mcim && resolved.len() < file_ids.len() && !progress::is_cancelled() {
            let missing_ids: Vec<u64> = file_ids
                .iter()
                .copied()
                .filter(|id| !resolved.contains_key(id))
                .collect();
            fetch_cf_files_batched(
                MCIM_CF_API_BASE,
                &missing_ids,
                None,
                25,
                &mut resolved,
                file_ids.len(),
            );
            if active_batch_base.is_none() {
                active_batch_base = Some((MCIM_CF_API_BASE.into(), None, 25));
            }
        }
    }

    // Per-file fallback via api.curse.tools -> api.cfwidget.com for any remaining IDs
    // (skip when custom test server is configured so offline tests never hit the internet).
    if std::env::var("MC_LAUNCHER_CF_API_BASE").is_err()
        && resolved.len() < entries.len()
        && !progress::is_cancelled()
    {
        let remaining: Vec<&CfManifestEntry> = entries
            .iter()
            .filter(|e| !resolved.contains_key(&e.file_id))
            .collect();
        let done = AtomicUsize::new(resolved.len());
        let extras = Mutex::new(Vec::new());
        let workers = remaining.len().clamp(1, 8);
        if let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads(workers).build() {
            pool.install(|| {
                remaining.par_iter().for_each(|entry| {
                    if progress::is_cancelled() {
                        return;
                    }
                    if let Some(file) = fetch_cf_single_fallback(entry.project_id, entry.file_id) {
                        extras.lock().unwrap_or_else(|p| p.into_inner()).push(file);
                    }
                    let cur = done.fetch_add(1, Ordering::Relaxed) + 1;
                    progress::batch(progress::BatchEvent {
                        label: "Resolving CurseForge files".into(),
                        done_files: cur.min(entries.len()),
                        total_files: entries.len(),
                        done_bytes: 0,
                        total_bytes: 0,
                        active_workers: workers,
                        source: "CurseForge".into(),
                        chunked: false,
                        retries: 0,
                    });
                });
            });
        }
        for file in extras.into_inner().unwrap_or_default() {
            resolved.entry(file.file_id).or_insert(file);
        }
    }

    // Fetch classId for resolved entries whose category wasn't already known from modlist.html.
    let mut need_class: Vec<u64> = Vec::new();
    let mut seen_mods = HashSet::new();
    for entry in entries {
        if entry.html_category.is_none() {
            if let Some(file) = resolved.get(&entry.file_id) {
                if file.class_id.is_none()
                    && file.project_id > 0
                    && seen_mods.insert(file.project_id)
                {
                    need_class.push(file.project_id);
                }
            }
        }
    }
    if !need_class.is_empty() && !progress::is_cancelled() {
        if let Some((base, key, chunk)) = active_batch_base {
            let mod_info = fetch_cf_mods_batched(&base, &need_class, key.as_deref(), chunk);
            for file in resolved.values_mut() {
                if let Some((class_id, url)) = mod_info.get(&file.project_id) {
                    if file.class_id.is_none() {
                        file.class_id = *class_id;
                    }
                    if file.website_url.is_none() {
                        file.website_url = url.clone();
                    }
                }
            }
        }
    }

    resolved
}

fn target_subdir_for_cf_file(
    instance_dir: &Path,
    file_name: &str,
    class_id: Option<u64>,
    html_category: Option<&str>,
) -> &'static str {
    let lower_name = file_name.to_ascii_lowercase();
    let is_jar = lower_name.ends_with(".jar");
    let cat = html_category.unwrap_or("");
    if class_id == Some(12) || cat == "texture-packs" {
        return "resourcepacks";
    }
    if class_id == Some(6552) || cat == "shaders" {
        return "shaderpacks";
    }
    if class_id == Some(6945) || cat == "data-packs" {
        if is_jar {
            return "mods";
        }
        if instance_dir.join("config/paxi").is_dir() {
            return "config/paxi/datapacks";
        }
        if instance_dir.join("config/openloader/data").is_dir() {
            return "config/openloader/data";
        }
        return "datapacks";
    }
    if !is_jar && lower_name.ends_with(".zip") {
        // Fallback when neither classId nor modlist.html gave a category.
        return "resourcepacks";
    }
    "mods"
}

fn find_in_manual_dir(
    manual_dir: &Path,
    file_name: &str,
    expected_sha1: Option<&str>,
) -> Option<PathBuf> {
    let direct = manual_dir.join(file_name);
    if direct.is_file() {
        if let Some(sha1) = expected_sha1 {
            if util::sha1_file(&direct)
                .ok()
                .is_some_and(|h| h.eq_ignore_ascii_case(sha1))
            {
                return Some(direct);
            }
        } else {
            return Some(direct);
        }
    }
    if let Some(sha1) = expected_sha1 {
        if let Ok(entries) = fs::read_dir(manual_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_file()
                    && util::sha1_file(&p)
                        .ok()
                        .is_some_and(|h| h.eq_ignore_ascii_case(sha1))
                {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn write_missing_files_note(instance_dir: &Path, missing: &[MissingModpackFile]) {
    if missing.is_empty() {
        return;
    }
    let mut lines = vec![
        "# Hot-RS-Launcher — Modpack files that could not be downloaded automatically".to_string(),
        "# Download these files in your browser and drag-and-drop them onto the TUI,".to_string(),
        "# or run: hot-rs-launcher import <file> -v <instance>".to_string(),
        String::new(),
    ];
    for item in missing {
        lines.push(format!(
            "- [{}] {} -> {}/  ({})",
            item.file_id,
            item.file_name.as_deref().unwrap_or("(unknown filename)"),
            item.target_dir,
            item.url
        ));
        lines.push(format!("  reason: {}", item.reason));
    }
    let _ = util::atomic_write(
        &instance_dir.join("MISSING_FILES.txt"),
        lines.join("\n").as_bytes(),
    );
}

fn download_curseforge_entries(
    instance_dir: &Path,
    entries: &[CfManifestEntry],
    options: &ModpackImportOptions,
) -> AppResult<(usize, Vec<MissingModpackFile>)> {
    if entries.is_empty() {
        return Ok((0, Vec::new()));
    }
    let resolved = resolve_curseforge_files(entries, options.cf_api_key.as_deref());
    if progress::is_cancelled() {
        return Err("Cancelled".into());
    }

    let prefer_mcim = http::source_mode() != SourceMode::Official;
    let mut batch_items = Vec::new();
    let mut item_meta: HashMap<PathBuf, (CfManifestEntry, Option<String>, String)> = HashMap::new();
    let mut missing_files = Vec::new();
    let mut local_ready = 0usize;

    for entry in entries {
        let fallback_browser_url = entry
            .html_url
            .as_deref()
            .map(|u| format!("{}/files/{}", u.trim_end_matches('/'), entry.file_id))
            .unwrap_or_else(|| {
                format!(
                    "https://www.curseforge.com/projects/{}/files/{}",
                    entry.project_id, entry.file_id
                )
            });

        let Some(file) = resolved.get(&entry.file_id) else {
            if entry.required {
                missing_files.push(MissingModpackFile {
                    project_id: entry.project_id,
                    file_id: entry.file_id,
                    file_name: None,
                    target_dir: "mods".into(),
                    url: fallback_browser_url,
                    reason: "Could not resolve CurseForge file metadata".into(),
                });
            }
            continue;
        };

        let safe_name = Path::new(&file.file_name)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("cf-{}-{}.jar", entry.project_id, entry.file_id));
        if util::validate_component(&safe_name).is_err() {
            missing_files.push(MissingModpackFile {
                project_id: entry.project_id,
                file_id: entry.file_id,
                file_name: Some(file.file_name.clone()),
                target_dir: "mods".into(),
                url: fallback_browser_url,
                reason: "Unsafe filename returned by CurseForge metadata".into(),
            });
            continue;
        }

        let subdir = target_subdir_for_cf_file(
            instance_dir,
            &safe_name,
            file.class_id,
            entry.html_category.as_deref(),
        );
        let rel = format!("{subdir}/{safe_name}");
        let target = util::safe_join(instance_dir, &rel)?;

        if target.exists() {
            local_ready += 1;
            continue;
        }

        if let Some(manual_dir) = options.manual_dir.as_deref() {
            if let Some(local_src) =
                find_in_manual_dir(manual_dir, &safe_name, file.sha1.as_deref())
            {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&local_src, &target)?;
                local_ready += 1;
                continue;
            }
        }

        let urls = forgecdn_urls(
            file.file_id,
            &file.file_name,
            file.download_url.as_deref(),
            prefer_mcim,
        );
        let Some(primary_url) = urls.first().cloned() else {
            missing_files.push(MissingModpackFile {
                project_id: entry.project_id,
                file_id: entry.file_id,
                file_name: Some(safe_name),
                target_dir: subdir.into(),
                url: fallback_browser_url,
                reason: "No download URL available".into(),
            });
            continue;
        };
        let fallback_urls = urls.into_iter().skip(1).collect();
        let browser_url = file
            .website_url
            .as_deref()
            .map(|u| format!("{}/files/{}", u.trim_end_matches('/'), entry.file_id))
            .unwrap_or(fallback_browser_url);

        item_meta.insert(
            target.clone(),
            (entry.clone(), Some(safe_name.clone()), browser_url),
        );
        batch_items.push(BatchItem {
            url: primary_url,
            fallback_urls,
            dest: target,
            label: safe_name,
            sha1: file.sha1.clone(),
            expected_size: file.file_length,
        });
    }

    let attempted = batch_items.len();
    let mut downloaded_ok = 0usize;
    if !batch_items.is_empty() {
        let (report, failures) = http::download_batch_partial(
            batch_items,
            BatchOptions::new("CurseForge modpack files", options.threads.max(1)),
        )
        .map_err(AppError::Http)?;
        downloaded_ok = report.cached + report.downloaded;
        for (failed_item, err) in failures {
            let subdir = failed_item
                .dest
                .parent()
                .and_then(|p| p.strip_prefix(instance_dir).ok())
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| "mods".into());
            if let Some((entry, fname, browser_url)) = item_meta.remove(&failed_item.dest) {
                missing_files.push(MissingModpackFile {
                    project_id: entry.project_id,
                    file_id: entry.file_id,
                    file_name: fname,
                    target_dir: subdir,
                    url: browser_url,
                    reason: err,
                });
            }
        }
    }

    let total_ready = local_ready + downloaded_ok;
    // If every single remote file failed (e.g. machine is completely offline),
    // fail hard so PartialDir cleans up instead of publishing an empty shell.
    if total_ready == 0 && (attempted > 0 || !missing_files.is_empty()) {
        let hint = if resolve_cf_api_key(options.cf_api_key.as_deref()).is_none() {
            " (check network/proxy, or pass --cf-api-key / CURSEFORGE_API_KEY)"
        } else {
            ""
        };
        return Err(AppError::Generic(format!(
            "Failed to resolve/download all {} CurseForge modpack file(s){hint}",
            entries.len()
        )));
    }

    write_missing_files_note(instance_dir, &missing_files);
    Ok((total_ready, missing_files))
}

fn import_curseforge(
    game_dir: &Path,
    archive: &Path,
    summary: &ModpackSummary,
    options: &ModpackImportOptions,
) -> AppResult<ModpackImport> {
    let manager = InstanceManager::new(game_dir);
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file).map_err(zip_error)?;
    let mut names = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            names.push(entry.name().replace('\\', "/"));
        }
    }
    let manifest_name = find_entry_ci(&names, &summary.root_prefix, "manifest.json")
        .ok_or_else(|| AppError::Generic("Archive missing manifest.json".into()))?;
    let manifest: serde_json::Value =
        serde_json::from_str(&read_zip_text(&mut zip, &manifest_name, 16 * 1024 * 1024)?)?;

    let html_links = find_entry_ci(&names, &summary.root_prefix, "modlist.html")
        .and_then(|name| read_zip_text(&mut zip, &name, 8 * 1024 * 1024).ok())
        .map(|html| parse_modlist_html(&html))
        .unwrap_or_default();

    let overrides_dir = manifest["overrides"]
        .as_str()
        .map(|s| s.trim().trim_matches('/'))
        .filter(|s| !s.is_empty())
        .unwrap_or("overrides")
        .to_string();
    let overrides_prefix = format!("{overrides_dir}/");

    let (id, dir, guard) = prepare_instance_dir(
        &manager,
        options.name.as_deref(),
        &summary.name,
        &summary.mc_version,
    )?;

    let root_prefix = summary.root_prefix.clone();
    let overrides =
        util::extract_zip_entries(&mut zip, &dir, util::ZipLimits::default(), |name| {
            let rel = strip_prefix_ci(name, &root_prefix)?;
            [overrides_prefix.as_str(), "client-overrides/"]
                .iter()
                .find_map(|prefix| rel.strip_prefix(prefix).map(str::to_string))
                .filter(|relative| !relative.is_empty())
        })?;
    drop(zip);

    let base_json = fetch_base_version_clean(&manager, &summary.mc_version)?;

    let raw_files = manifest["files"].as_array().cloned().unwrap_or_default();
    let align_html = html_links.len() == raw_files.len();
    let mut cf_entries = Vec::with_capacity(raw_files.len());
    for (idx, item) in raw_files.iter().enumerate() {
        let Some(project_id) = item["projectID"].as_u64() else {
            continue;
        };
        let Some(file_id) = item["fileID"].as_u64() else {
            continue;
        };
        let required = item["required"].as_bool().unwrap_or(true);
        let (html_url, html_category) = if align_html {
            let (u, c) = &html_links[idx];
            (Some(u.clone()), c.clone())
        } else {
            (None, None)
        };
        cf_entries.push(CfManifestEntry {
            project_id,
            file_id,
            required,
            html_category,
            html_url,
        });
    }

    let (files, missing_files) = download_curseforge_entries(&dir, &cf_entries, options)?;
    let notes = summary
        .version
        .as_deref()
        .map(|v| format!("CurseForge {} {v}", summary.name));
    let ram = finalize_instance(&dir, &id, base_json, summary, None, notes, guard)?;

    Ok(ModpackImport {
        id,
        base: summary.mc_version.clone(),
        loader: summary.loader.clone(),
        loader_version: summary.loader_version.clone(),
        format: summary.format.code().into(),
        files,
        overrides,
        recommended_ram_mb: ram,
        missing_files,
    })
}

fn import_mcbbs(
    game_dir: &Path,
    archive: &Path,
    summary: &ModpackSummary,
    options: &ModpackImportOptions,
) -> AppResult<ModpackImport> {
    let manager = InstanceManager::new(game_dir);
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file).map_err(zip_error)?;
    let mut names = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            names.push(entry.name().replace('\\', "/"));
        }
    }
    let meta_name = find_entry_ci(&names, &summary.root_prefix, "mcbbs.packmeta")
        .ok_or_else(|| AppError::Generic("Archive missing mcbbs.packmeta".into()))?;
    let meta: serde_json::Value =
        serde_json::from_str(&read_zip_text(&mut zip, &meta_name, 16 * 1024 * 1024)?)?;

    let (id, dir, guard) = prepare_instance_dir(
        &manager,
        options.name.as_deref(),
        &summary.name,
        &summary.mc_version,
    )?;

    let root_prefix = summary.root_prefix.clone();
    let overrides =
        util::extract_zip_entries(&mut zip, &dir, util::ZipLimits::default(), |name| {
            let rel = strip_prefix_ci(name, &root_prefix)?;
            rel.strip_prefix("overrides/")
                .map(str::to_string)
                .filter(|relative| !relative.is_empty())
        })?;
    drop(zip);

    let base_json = fetch_base_version_clean(&manager, &summary.mc_version)?;

    let mut cf_entries = Vec::new();
    for item in meta["files"].as_array().into_iter().flatten() {
        if let (Some(project_id), Some(file_id)) =
            (item["projectID"].as_u64(), item["fileID"].as_u64())
        {
            cf_entries.push(CfManifestEntry {
                project_id,
                file_id,
                required: item["force"].as_bool().unwrap_or(true),
                html_category: None,
                html_url: None,
            });
        }
    }
    let (files, missing_files) = download_curseforge_entries(&dir, &cf_entries, options)?;
    let jvm_args = meta["launchInfo"]["javaArgument"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|s| !s.trim().is_empty());
    let ram = finalize_instance(&dir, &id, base_json, summary, jvm_args, None, guard)?;

    Ok(ModpackImport {
        id,
        base: summary.mc_version.clone(),
        loader: summary.loader.clone(),
        loader_version: summary.loader_version.clone(),
        format: summary.format.code().into(),
        files,
        overrides,
        recommended_ram_mb: ram,
        missing_files,
    })
}

// ─── MultiMC / Prism Launcher (.zip) ───────────────────────────────

fn import_multimc(
    game_dir: &Path,
    archive: &Path,
    summary: &ModpackSummary,
    options: &ModpackImportOptions,
) -> AppResult<ModpackImport> {
    let manager = InstanceManager::new(game_dir);
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file).map_err(zip_error)?;
    let mut names = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            names.push(entry.name().replace('\\', "/"));
        }
    }
    let mut jvm_args = None;
    let mut notes = None;
    if let Some(cfg_name) = find_entry_ci(&names, &summary.root_prefix, "instance.cfg") {
        if let Ok(text) = read_zip_text(&mut zip, &cfg_name, 1024 * 1024) {
            let props = parse_ini_kv(&text);
            jvm_args = props.get("JvmArgs").cloned().filter(|s| !s.is_empty());
            notes = props.get("notes").cloned().filter(|s| !s.is_empty());
        }
    }

    let (id, dir, guard) = prepare_instance_dir(
        &manager,
        options.name.as_deref(),
        &summary.name,
        &summary.mc_version,
    )?;

    let root_prefix = summary.root_prefix.clone();
    let overrides =
        util::extract_zip_entries(&mut zip, &dir, util::ZipLimits::default(), |name| {
            let rel = strip_prefix_ci(name, &root_prefix)?;
            [".minecraft/", "minecraft/"]
                .iter()
                .find_map(|prefix| rel.strip_prefix(prefix).map(str::to_string))
                .filter(|relative| !relative.is_empty())
        })?;
    drop(zip);

    let base_json = fetch_base_version_clean(&manager, &summary.mc_version)?;
    let ram = finalize_instance(&dir, &id, base_json, summary, jvm_args, notes, guard)?;

    Ok(ModpackImport {
        id,
        base: summary.mc_version.clone(),
        loader: summary.loader.clone(),
        loader_version: summary.loader_version.clone(),
        format: summary.format.code().into(),
        files: 0,
        overrides,
        recommended_ram_mb: ram,
        missing_files: Vec::new(),
    })
}

// ─── HMCL (.zip) & Bundled Client (.zip) ───────────────────────────

fn import_hmcl(
    game_dir: &Path,
    archive: &Path,
    summary: &ModpackSummary,
    options: &ModpackImportOptions,
) -> AppResult<ModpackImport> {
    let manager = InstanceManager::new(game_dir);
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file).map_err(zip_error)?;

    let (id, dir, guard) = prepare_instance_dir(
        &manager,
        options.name.as_deref(),
        &summary.name,
        &summary.mc_version,
    )?;

    let root_prefix = summary.root_prefix.clone();
    let overrides =
        util::extract_zip_entries(&mut zip, &dir, util::ZipLimits::default(), |name| {
            let rel = strip_prefix_ci(name, &root_prefix)?;
            ["minecraft/", "overrides/"]
                .iter()
                .find_map(|prefix| rel.strip_prefix(prefix).map(str::to_string))
                .filter(|relative| !relative.is_empty() && !relative.starts_with("versions/"))
        })?;
    drop(zip);

    let base_json = fetch_base_version_clean(&manager, &summary.mc_version)?;
    let ram = finalize_instance(&dir, &id, base_json, summary, None, None, guard)?;

    Ok(ModpackImport {
        id,
        base: summary.mc_version.clone(),
        loader: summary.loader.clone(),
        loader_version: summary.loader_version.clone(),
        format: summary.format.code().into(),
        files: 0,
        overrides,
        recommended_ram_mb: ram,
        missing_files: Vec::new(),
    })
}

fn import_bundled_zip(
    game_dir: &Path,
    archive: &Path,
    summary: &ModpackSummary,
    options: &ModpackImportOptions,
) -> AppResult<ModpackImport> {
    let manager = InstanceManager::new(game_dir);
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file).map_err(zip_error)?;

    let (id, dir, guard) = prepare_instance_dir(
        &manager,
        options.name.as_deref(),
        &summary.name,
        &summary.mc_version,
    )?;

    let root_prefix = summary.root_prefix.clone();
    let overrides =
        util::extract_zip_entries(&mut zip, &dir, util::ZipLimits::default(), |name| {
            let rel = strip_prefix_ci(name, &root_prefix)?;
            for prefix in [".minecraft/", "minecraft/", "overrides/", ""] {
                if let Some(sub) = rel.strip_prefix(prefix) {
                    if is_client_content_path(sub) {
                        return Some(sub.to_string());
                    }
                    // Also extract version-isolated mods/config inside versions/<ver>/.
                    if let Some(after_ver) = sub.strip_prefix("versions/") {
                        if let Some((_, inner)) = after_ver.split_once('/') {
                            if is_client_content_path(inner) {
                                return Some(inner.to_string());
                            }
                        }
                    }
                }
            }
            None
        })?;
    drop(zip);

    let base_json = fetch_base_version_clean(&manager, &summary.mc_version)?;
    let ram = finalize_instance(&dir, &id, base_json, summary, None, None, guard)?;

    Ok(ModpackImport {
        id,
        base: summary.mc_version.clone(),
        loader: summary.loader.clone(),
        loader_version: summary.loader_version.clone(),
        format: summary.format.code().into(),
        files: 0,
        overrides,
        recommended_ram_mb: ram,
        missing_files: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::FileOptions::default();
        for (name, bytes) in entries {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn seed_vanilla_version(game_dir: &Path, mc: &str) {
        let vdir = game_dir.join("versions").join(mc);
        fs::create_dir_all(&vdir).unwrap();
        fs::write(
            vdir.join(format!("{mc}.json")),
            serde_json::json!({
                "id": mc,
                "mainClass": "net.minecraft.client.main.Main",
                "libraries": []
            })
            .to_string(),
        )
        .unwrap();
    }

    #[test]
    fn parse_loader_spec_covers_all_loaders() {
        assert_eq!(
            parse_loader_spec("forge-47.4.20"),
            Some(("forge".into(), Some("47.4.20".into())))
        );
        assert_eq!(
            parse_loader_spec("neoforge-21.1.72"),
            Some(("neoforge".into(), Some("21.1.72".into())))
        );
        assert_eq!(
            parse_loader_spec("fabric-0.16.5"),
            Some(("fabric".into(), Some("0.16.5".into())))
        );
        assert_eq!(
            parse_loader_spec("quilt-0.26.0"),
            Some(("quilt".into(), Some("0.26.0".into())))
        );
    }

    #[test]
    fn curseforge_zip_imports_with_mock_api_routing_ram_and_manual_dir() {
        // Guard against concurrent env mutation in tests.
        static ENV_LOCK: Mutex<()> = Mutex::new(());
        let _lock = ENV_LOCK.lock().unwrap();

        let dir = tempfile::tempdir().unwrap();
        let game_dir = dir.path().join("mc");
        seed_vanilla_version(&game_dir, "1.20.1");

        let mod_bytes = b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
        let mod_sha1 = {
            use sha1::{Digest, Sha1};
            hex::encode(Sha1::digest(mod_bytes))
        };
        let pack_bytes = b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
        let pack_sha1 = mod_sha1.clone();
        let manual_bytes = b"MANUAL_JAR_CONTENT_OK";
        let manual_sha1 = {
            use sha1::{Digest, Sha1};
            hex::encode(Sha1::digest(manual_bytes))
        };

        let manual_dir = dir.path().join("manual");
        fs::create_dir_all(&manual_dir).unwrap();
        fs::write(manual_dir.join("manual-mod.jar"), manual_bytes).unwrap();

        // Start a tiny local HTTP server that serves /v1/mods/files, /cdn/mod.jar, /cdn/tp.zip.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");
        let base_clone = base_url.clone();
        let mod_sha1_c = mod_sha1.clone();
        let pack_sha1_c = pack_sha1.clone();
        let manual_sha1_c = manual_sha1.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..8 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let mut req_buf = [0u8; 4096];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let (status, content_type, body): (&str, &str, Vec<u8>) =
                    if first_line.starts_with("POST /v1/mods/files") {
                        let json = serde_json::json!({
                            "data": [
                                {
                                    "id": 1001,
                                    "modId": 10,
                                    "fileName": "cool-mod.jar",
                                    "fileLength": mod_bytes.len(),
                                    "hashes": [{"algo": 1, "value": mod_sha1_c}],
                                    "downloadUrl": format!("{base_clone}/cdn/cool-mod.jar")
                                },
                                {
                                    "id": 1002,
                                    "modId": 20,
                                    "fileName": "pretty-pack.zip",
                                    "fileLength": pack_bytes.len(),
                                    "hashes": [{"algo": 1, "value": pack_sha1_c}],
                                    "downloadUrl": format!("{base_clone}/cdn/pretty-pack.zip")
                                },
                                {
                                    "id": 1003,
                                    "modId": 30,
                                    "fileName": "manual-mod.jar",
                                    "fileLength": manual_bytes.len(),
                                    "hashes": [{"algo": 1, "value": manual_sha1_c}],
                                    "downloadUrl": format!("{base_clone}/cdn/404.jar")
                                },
                                {
                                    "id": 1004,
                                    "modId": 40,
                                    "fileName": "paxi-compat.zip",
                                    "fileLength": pack_bytes.len(),
                                    "hashes": [{"algo": 1, "value": pack_sha1_c}],
                                    "downloadUrl": format!("{base_clone}/cdn/paxi-compat.zip")
                                },
                                {
                                    "id": 1005,
                                    "modId": 50,
                                    "fileName": "blocked-mod.jar",
                                    "fileLength": 123,
                                    "hashes": [],
                                    "downloadUrl": format!("{base_clone}/cdn/blocked.jar")
                                }
                            ]
                        });
                        ("200 OK", "application/json", json.to_string().into_bytes())
                    } else if first_line.starts_with("GET /cdn/cool-mod.jar") {
                        ("200 OK", "application/octet-stream", mod_bytes.to_vec())
                    } else if first_line.starts_with("GET /cdn/pretty-pack.zip")
                        || first_line.starts_with("GET /cdn/paxi-compat.zip")
                    {
                        ("200 OK", "application/octet-stream", pack_bytes.to_vec())
                    } else {
                        ("403 Forbidden", "text/plain", b"blocked".to_vec())
                    };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.write_all(&body);
                if first_line.starts_with("GET /cdn/blocked.jar") {
                    // allow retry passes
                }
            }
        });

        let archive = dir.path().join("bmc-test.zip");
        let manifest = serde_json::json!({
            "manifestType": "minecraftModpack",
            "manifestVersion": 1,
            "name": "BMC Test",
            "version": "v1",
            "overrides": "overrides",
            "minecraft": {
                "version": "1.20.1",
                "modLoaders": [{"id": "forge-47.4.20", "primary": true}],
                "recommendedRam": 6144
            },
            "files": [
                {"projectID": 10, "fileID": 1001, "required": true},
                {"projectID": 20, "fileID": 1002, "required": true},
                {"projectID": 30, "fileID": 1003, "required": true},
                {"projectID": 40, "fileID": 1004, "required": true},
                {"projectID": 50, "fileID": 1005, "required": true}
            ]
        });
        let modlist = r#"<ul>
<li><a href="https://www.curseforge.com/minecraft/mc-mods/cool">Cool</a></li>
<li><a href="https://www.curseforge.com/minecraft/texture-packs/pretty">Pretty</a></li>
<li><a href="https://www.curseforge.com/minecraft/mc-mods/manual">Manual</a></li>
<li><a href="https://www.curseforge.com/minecraft/data-packs/paxi-compat">Paxi</a></li>
<li><a href="https://www.curseforge.com/minecraft/mc-mods/blocked">Blocked</a></li>
</ul>"#;
        make_zip(
            &archive,
            &[
                ("manifest.json", manifest.to_string().as_bytes()),
                ("modlist.html", modlist.as_bytes()),
                ("overrides/config/paxi/datapack_load_order.json", b"{}"),
                ("overrides/options.txt", b"fov:0.0\n"),
            ],
        );

        let summary = inspect_modpack(&archive).unwrap();
        assert_eq!(summary.format, ModpackFormat::CurseForge);
        assert_eq!(summary.mc_version, "1.20.1");
        assert_eq!(summary.loader.as_deref(), Some("forge"));
        assert_eq!(summary.loader_version.as_deref(), Some("47.4.20"));
        assert_eq!(summary.remote_files, 5);
        assert_eq!(summary.recommended_ram_mb, Some(6144));

        std::env::set_var("MC_LAUNCHER_CF_API_BASE", &base_url);
        let result = import_modpack(
            &game_dir,
            &archive,
            &ModpackImportOptions {
                name: Some("bmc-custom".into()),
                cf_api_key: None,
                manual_dir: Some(manual_dir),
                threads: 2,
            },
        );
        std::env::remove_var("MC_LAUNCHER_CF_API_BASE");
        drop(server);

        let report = result.unwrap();
        assert_eq!(report.id, "bmc-custom");
        assert_eq!(report.format, "curseforge");
        assert_eq!(report.files, 4);
        assert_eq!(report.overrides, 2);
        assert_eq!(report.missing_files.len(), 1);
        assert_eq!(report.missing_files[0].file_id, 1005);

        let inst = game_dir.join("versions/bmc-custom");
        assert!(inst.join("mods/cool-mod.jar").is_file());
        assert!(inst.join("mods/manual-mod.jar").is_file());
        assert!(inst.join("resourcepacks/pretty-pack.zip").is_file());
        assert!(inst.join("config/paxi/datapacks/paxi-compat.zip").is_file());
        assert!(inst.join("options.txt").is_file());
        assert!(inst.join("MISSING_FILES.txt").is_file());
        let marker = InstanceMarker::read(&inst).unwrap();
        assert_eq!(marker.pack.as_deref(), Some("curseforge"));
        assert_eq!(marker.loader.as_deref(), Some("forge"));
        assert!(marker.ram_mb.is_some());
    }

    #[test]
    fn multimc_mcbbs_and_bundled_zip_modpacks_import_offline() {
        let dir = tempfile::tempdir().unwrap();
        let game_dir = dir.path().join("mc");
        seed_vanilla_version(&game_dir, "1.20.1");

        // 1. MultiMC / Prism zip wrapped in a top-level folder
        let mmc_zip = dir.path().join("prism-pack.zip");
        let mmc_pack = serde_json::json!({
            "components": [
                {"uid": "net.minecraft", "version": "1.20.1"},
                {"uid": "net.fabricmc.fabric-loader", "version": "0.16.5"}
            ]
        });
        make_zip(
            &mmc_zip,
            &[
                ("MyPrismPack/mmc-pack.json", mmc_pack.to_string().as_bytes()),
                (
                    "MyPrismPack/instance.cfg",
                    b"name=Prism Adventure\nMaxMemAlloc=5120\nJvmArgs=-Dfoo=bar\n",
                ),
                ("MyPrismPack/.minecraft/mods/demo.jar", b"jar-bytes"),
                ("MyPrismPack/.minecraft/config/demo.toml", b"ok = true"),
            ],
        );
        let mmc_report =
            import_modpack(&game_dir, &mmc_zip, &ModpackImportOptions::default()).unwrap();
        assert_eq!(mmc_report.format, "multimc");
        assert_eq!(mmc_report.loader.as_deref(), Some("fabric"));
        assert_eq!(mmc_report.overrides, 2);
        assert!(game_dir
            .join("versions")
            .join(&mmc_report.id)
            .join("mods/demo.jar")
            .is_file());

        // 2. MCBBS zip
        let mcbbs_zip = dir.path().join("mcbbs-pack.zip");
        let mcbbs_meta = serde_json::json!({
            "name": "MCBBS Pack",
            "version": "1.0",
            "addons": [
                {"id": "game", "version": "1.20.1"},
                {"id": "neoforge", "version": "47.1.106"}
            ],
            "launchInfo": {"minMemory": 4096},
            "files": []
        });
        make_zip(
            &mcbbs_zip,
            &[
                ("mcbbs.packmeta", mcbbs_meta.to_string().as_bytes()),
                ("overrides/mods/local.jar", b"local-jar"),
            ],
        );
        let mcbbs_report =
            import_modpack(&game_dir, &mcbbs_zip, &ModpackImportOptions::default()).unwrap();
        assert_eq!(mcbbs_report.format, "mcbbs");
        assert_eq!(mcbbs_report.loader.as_deref(), Some("neoforge"));
        assert!(game_dir
            .join("versions")
            .join(&mcbbs_report.id)
            .join("mods/local.jar")
            .is_file());

        // 3. Bundled standalone client zip ("懒人包")
        let bundled = dir.path().join("lazy-pack.zip");
        make_zip(
            &bundled,
            &[
                (
                    ".minecraft/versions/1.20.1-forge/1.20.1-forge.json",
                    br#"{"id":"1.20.1-forge","inheritsFrom":"1.20.1","libraries":[{"name":"net.minecraftforge:forge:1.20.1-47.2.0"}]}"#,
                ),
                (".minecraft/mods/bundled.jar", b"bundled-jar"),
                (".minecraft/options.txt", b"lang:zh_cn\n"),
            ],
        );
        let bundled_report =
            import_modpack(&game_dir, &bundled, &ModpackImportOptions::default()).unwrap();
        assert_eq!(bundled_report.format, "zip");
        assert_eq!(bundled_report.base, "1.20.1");
        assert_eq!(bundled_report.loader.as_deref(), Some("forge"));
        assert!(game_dir
            .join("versions")
            .join(&bundled_report.id)
            .join("mods/bundled.jar")
            .is_file());
    }
}
