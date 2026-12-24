//! Mod management — search, install, list, disable, enable, uninstall mods.

use std::path::{Path, PathBuf};

use crate::modrinth;

/// How missing required mod dependencies are handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DependencyMode {
    /// Prompt on an interactive terminal (CLI default).
    Ask,
    /// Install required dependencies without prompting (TUI / --yes).
    Auto,
    /// Never install dependencies (--no-deps).
    Skip,
}

pub struct ModManager {
    pub game_dir: PathBuf,
}

/// Whether an installed jar file satisfies a Modrinth slug.
///
/// `sodium-extra.jar` must not count as `sodium`: a dependency would then be
/// silently skipped and the game would crash on a missing mod.
fn jar_matches_slug(file: &str, slug: &str) -> bool {
    if slug.is_empty() {
        return false;
    }
    let stem = file.strip_suffix(".jar").unwrap_or(file);
    if stem == slug {
        return true;
    }
    let Some(rest) = stem.strip_prefix(slug) else {
        return false;
    };
    let rest = rest
        .strip_prefix('-')
        .or_else(|| rest.strip_prefix('_'))
        .or_else(|| rest.strip_prefix('.'));
    // Only a version suffix counts. `sodium-extra` is a different mod and
    // must not satisfy a `sodium` dependency; the jar metadata check below
    // covers names like `sodium-fabric-0.5.8.jar`.
    rest.is_some_and(|rest| rest.chars().next().is_some_and(|c| c.is_ascii_digit()))
}

/// Extracted local metadata from a mod JAR's descriptor file.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct ModMeta {
    pub id: Option<String>,
    pub name: Option<String>,
    pub version: Option<String>,
    pub authors: Vec<String>,
    pub description: Option<String>,
    pub loader: Option<String>,
}

/// Extract numeric runs from a version string without compiling regexes.
pub(crate) fn extract_version_numbers(value: &str) -> Vec<u32> {
    let mut nums = Vec::new();
    let mut current: Option<u32> = None;
    for byte in value.bytes() {
        if byte.is_ascii_digit() {
            let digit = (byte - b'0') as u32;
            current = Some(
                current
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit),
            );
        } else if let Some(num) = current.take() {
            nums.push(num);
        }
    }
    if let Some(num) = current {
        nums.push(num);
    }
    nums
}

fn is_plain_mc_version(value: &str) -> bool {
    let mut parts = value.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return false;
    };
    let patch = parts.next();
    if parts.next().is_some() {
        return false;
    }
    !major.is_empty()
        && major.bytes().all(|b| b.is_ascii_digit())
        && !minor.is_empty()
        && minor.bytes().all(|b| b.is_ascii_digit())
        && patch.is_none_or(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

fn parse_toml_field(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(key) else {
            continue;
        };
        if !rest.starts_with([' ', '\t', '=']) {
            continue;
        }
        let Some((_, raw_val)) = rest.split_once('=') else {
            continue;
        };
        let val = raw_val.trim();
        // Skip multiline triple-quoted markers handled separately or simple quoted strings.
        if let Some(inner) = val.strip_prefix('"').and_then(|s| s.split('"').next()) {
            let cleaned = inner.trim();
            if !cleaned.is_empty() && !cleaned.starts_with("${") {
                return Some(cleaned.to_string());
            }
        } else if let Some(inner) = val.strip_prefix('\'').and_then(|s| s.split('\'').next()) {
            let cleaned = inner.trim();
            if !cleaned.is_empty() && !cleaned.starts_with("${") {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

fn parse_json_authors(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|item| {
                item.as_str()
                    .map(str::trim)
                    .or_else(|| item.get("name").and_then(|v| v.as_str()).map(str::trim))
                    .filter(|s| !s.is_empty())
                    .map(String::from)
            })
            .take(5)
            .collect(),
        serde_json::Value::Object(map) => map.keys().take(5).cloned().collect(),
        serde_json::Value::String(s) if !s.trim().is_empty() => vec![s.trim().to_string()],
        _ => Vec::new(),
    }
}

/// Read structured mod metadata from a `.jar` or `.jar.disabled` archive.
pub fn read_mod_meta(path: &Path) -> Option<ModMeta> {
    let file = std::fs::File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    for (name, loader_hint) in [
        ("fabric.mod.json", "Fabric"),
        ("quilt.mod.json", "Quilt"),
        ("META-INF/neoforge.mods.toml", "NeoForge"),
        ("META-INF/mods.toml", "Forge"),
        ("mcmod.info", "Forge"),
    ] {
        let Ok(mut entry) = archive.by_name(name) else {
            continue;
        };
        if entry.size() > 1024 * 1024 {
            continue;
        }
        let mut text = String::new();
        if std::io::Read::read_to_string(&mut entry, &mut text).is_err() {
            continue;
        }
        if name == "fabric.mod.json" {
            let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            return Some(ModMeta {
                id: parsed["id"].as_str().map(|s| s.to_ascii_lowercase()),
                name: parsed["name"].as_str().map(|s| s.trim().to_string()),
                version: parsed["version"].as_str().map(|s| s.trim().to_string()),
                authors: parse_json_authors(&parsed["authors"]),
                description: parsed["description"]
                    .as_str()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                loader: Some(loader_hint.to_string()),
            });
        }
        if name == "quilt.mod.json" {
            let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            let ql = &parsed["quilt_loader"];
            let meta = &ql["metadata"];
            return Some(ModMeta {
                id: ql["id"]
                    .as_str()
                    .or_else(|| parsed["id"].as_str())
                    .map(|s| s.to_ascii_lowercase()),
                name: meta["name"].as_str().map(|s| s.trim().to_string()),
                version: ql["version"].as_str().map(|s| s.trim().to_string()),
                authors: parse_json_authors(&meta["contributors"]),
                description: meta["description"]
                    .as_str()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                loader: Some(loader_hint.to_string()),
            });
        }
        if name == "mcmod.info" {
            let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            let entry_val = parsed
                .as_array()
                .and_then(|arr| arr.first())
                .or_else(|| parsed["modList"].as_array().and_then(|arr| arr.first()));
            if let Some(m) = entry_val {
                return Some(ModMeta {
                    id: m["modid"].as_str().map(|s| s.to_ascii_lowercase()),
                    name: m["name"].as_str().map(|s| s.trim().to_string()),
                    version: m["version"].as_str().map(|s| s.trim().to_string()),
                    authors: parse_json_authors(&m["authorList"]),
                    description: m["description"]
                        .as_str()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                    loader: Some(loader_hint.to_string()),
                });
            }
            continue;
        }
        // TOML (Forge / NeoForge)
        let id = parse_toml_field(&text, "modId").map(|s| s.to_ascii_lowercase());
        let display_name = parse_toml_field(&text, "displayName");
        let version = parse_toml_field(&text, "version");
        let authors = parse_toml_field(&text, "authors")
            .map(|s| {
                s.split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        let description = parse_toml_field(&text, "description");
        if id.is_some() || display_name.is_some() {
            return Some(ModMeta {
                id,
                name: display_name,
                version,
                authors,
                description,
                loader: Some(loader_hint.to_string()),
            });
        }
    }
    None
}

/// Read the mod id from a jar's metadata, so dependency detection does not
/// depend on guessing from filenames.
fn read_mod_id(path: &Path) -> Option<String> {
    read_mod_meta(path).and_then(|meta| meta.id)
}

impl ModManager {
    pub fn new(game_dir: &Path) -> Self {
        ModManager {
            game_dir: game_dir.to_path_buf(),
        }
    }

    /// Get the mods directory for a Minecraft version.
    ///
    /// Never exits the process: this is called from TUI worker threads where a
    /// `die!` would tear down the terminal. An unsafe id maps to a directory
    /// that cannot escape `versions/` and is reported instead of used silently.
    pub fn mods_dir(&self, mc_version: &str) -> PathBuf {
        let safe = match crate::util::validate_component(mc_version) {
            Ok(()) => mc_version,
            Err(_) => {
                crate::warn_msg!("Unsafe instance id in mods path: {mc_version:?}");
                "__invalid_instance__"
            }
        };
        self.game_dir.join("versions").join(safe).join("mods")
    }

    /// List installed Minecraft versions.
    pub fn list_installed_versions(game_dir: &Path) -> Vec<String> {
        let versions_dir = game_dir.join("versions");
        if !versions_dir.exists() {
            return Vec::new();
        }
        let mut vers: Vec<String> = std::fs::read_dir(&versions_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                e.path().join(format!("{}.json", name)).exists()
            })
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();

        // Sort by version number (pre-extract numeric keys instead of recompiling regexes per compare)
        vers.sort_by(|a, b| {
            extract_version_numbers(a)
                .cmp(&extract_version_numbers(b))
                .then_with(|| a.cmp(b))
        });
        vers
    }

    /// Get loader support info for a project.
    pub fn loader_support(
        &self,
        project_id: &str,
    ) -> Result<std::collections::BTreeMap<String, (String, String)>, String> {
        let versions = modrinth::get_project_versions_result(project_id, None, None)?;
        Ok(Self::summarize_loader_support(&versions))
    }

    /// Summarize loader support from version data.
    /// Returns map: loader -> (highest MC version, mod version).
    pub fn summarize_loader_support(
        versions: &serde_json::Value,
    ) -> std::collections::BTreeMap<String, (String, String)> {
        let mut support: std::collections::BTreeMap<String, (String, String)> =
            std::collections::BTreeMap::new();

        let Some(arr) = versions.as_array() else {
            return support;
        };

        for v in arr {
            let top = v["game_versions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str())
                .filter(|s| is_plain_mc_version(s))
                .max_by(|a, b| extract_version_numbers(a).cmp(&extract_version_numbers(b)))
                .map(String::from);

            if let Some(top_mc) = top {
                let top_nums = extract_version_numbers(&top_mc);
                let mod_ver = v["version_number"]
                    .as_str()
                    .unwrap_or(v["id"].as_str().unwrap_or("?"))
                    .to_string();

                for loader in v["loaders"].as_array().into_iter().flatten() {
                    let l = loader.as_str().unwrap_or("").to_lowercase();
                    let insert = match support.get(&l) {
                        Some((cur_mc, _)) => top_nums > extract_version_numbers(cur_mc),
                        None => true,
                    };
                    if insert {
                        support.insert(l, (top_mc.clone(), mod_ver.clone()));
                    }
                }
            }
        }

        support
    }

    /// Format loader support for display.
    pub fn format_loader_support(
        support: &std::collections::BTreeMap<String, (String, String)>,
    ) -> String {
        let loaders = ["fabric", "quilt", "forge", "neoforge"];
        let parts: Vec<String> = loaders
            .iter()
            .map(|l| {
                if let Some((mc, modver)) = support.get(*l) {
                    format!("{} <= MC {} ({})", l, mc, modver)
                } else {
                    format!("{} \u{2014}", l)
                }
            })
            .collect();
        parts.join("  |  ")
    }

    /// Detect installed loaders for a game version.
    fn detect_loaders(&self, mc_version: &str) -> Vec<String> {
        let marker = crate::instance::marker_for(&self.game_dir, mc_version);
        let mut found = Vec::new();
        if let Some(preferred) = marker.and_then(|marker| marker.loader) {
            if crate::instance::loader_profile_path(&self.game_dir, &preferred, mc_version)
                .is_some()
            {
                found.push(preferred);
            }
        }
        for loader in &["fabric", "quilt", "neoforge", "forge"] {
            if found.iter().any(|entry| entry == loader) {
                continue;
            }
            if crate::instance::loader_profile_path(&self.game_dir, loader, mc_version).is_some() {
                found.push(loader.to_string());
            }
        }
        found
    }

    /// Pick the appropriate loader.
    fn pick_loader(&self, mc_version: &str, preferred: Option<&str>) -> Option<String> {
        if let Some(p) = preferred {
            return Some(p.to_string());
        }
        let detected = self.detect_loaders(mc_version);
        if detected.is_empty() {
            return None;
        }
        if detected.len() == 1 {
            return Some(detected[0].clone());
        }
        let order = ["fabric", "quilt", "neoforge", "forge"];
        for loader in &order {
            if detected.contains(&loader.to_string()) {
                crate::info!(
                    "Multiple loaders detected; picked {}. Use --loader to override.",
                    loader
                );
                return Some(loader.to_string());
            }
        }
        Some(detected[0].clone())
    }

    /// Fallible install used by the TUI and batch optimization flow.
    pub fn install_with(
        &self,
        slug: &str,
        mc_version: &str,
        loader: Option<&str>,
        version_id: Option<&str>,
        dependencies: DependencyMode,
    ) -> Result<(Vec<PathBuf>, serde_json::Value, serde_json::Value), String> {
        self.install_inner(
            slug,
            mc_version,
            loader,
            version_id,
            dependencies,
            &mut std::collections::HashSet::new(),
        )
    }

    fn install_inner(
        &self,
        slug: &str,
        mc_version: &str,
        loader: Option<&str>,
        version_id: Option<&str>,
        dependencies: DependencyMode,
        visiting: &mut std::collections::HashSet<String>,
    ) -> Result<(Vec<PathBuf>, serde_json::Value, serde_json::Value), String> {
        crate::info!("Resolving mod: {}...", slug);
        let loader = self.pick_loader(mc_version, loader);
        let Some(ref loader_name) = loader else {
            // Without a loader the API returns every loader's files and the
            // newest one wins, so a vanilla instance silently got a Forge jar.
            return Err(format!(
                "No mod loader is installed for {mc_version}. Install one first \
                 (install-fabric / install-quilt / install-forge / install-neoforge) or pass --loader."
            ));
        };
        crate::info!("Using loader: {}", loader_name);

        let project = modrinth::get_project_result(slug)
            .map_err(|error| format!("Cannot resolve mod '{slug}': {error}"))?;
        let project_id = project["id"].as_str().unwrap_or(slug);
        if !visiting.insert(project_id.to_string()) {
            return Err(format!(
                "Cyclic mod dependency detected at {slug}; installation stopped."
            ));
        }

        let proj_title = project["title"].as_str().unwrap_or(slug);
        let base_mc = crate::instance::instance_base(&self.game_dir, mc_version);

        // When an explicit version ID (or version number) is provided — e.g.
        // picked in the CLI/TUI project detail page — resolve it directly
        // without artificially rejecting cross-minor builds.
        let target = if let Some(vid) = version_id {
            match modrinth::get_version_result(vid) {
                Ok(ver)
                    if ver["project_id"]
                        .as_str()
                        .is_none_or(|pid| pid == project_id) =>
                {
                    ver
                }
                _ => {
                    let all_versions =
                        modrinth::get_project_versions_result(project_id, None, None)
                            .map_err(|error| format!("Cannot list versions for {slug}: {error}"))?;
                    all_versions
                        .as_array()
                        .and_then(|arr| {
                            arr.iter().find(|v| {
                                v["id"].as_str() == Some(vid)
                                    || v["version_number"].as_str() == Some(vid)
                            })
                        })
                        .cloned()
                        .ok_or_else(|| format!("Version '{vid}' not found for {proj_title}"))?
                }
            }
        } else {
            let versions = modrinth::get_project_versions_result(
                project_id,
                loader.as_ref().map(|l| vec![l.clone()]).as_deref(),
                Some(std::slice::from_ref(&base_mc)),
            )
            .map_err(|error| format!("Cannot list versions for {slug}: {error}"))?;

            if versions.as_array().is_none_or(|a| a.is_empty()) {
                let extra = format!(
                    " for MC {}{}",
                    mc_version,
                    loader
                        .as_ref()
                        .map(|l| format!(" ({})", l))
                        .unwrap_or_default()
                );
                crate::error_msg!("No versions found for {}{}", proj_title, extra);

                let support = self.loader_support(project_id).unwrap_or_default();
                if !support.is_empty() {
                    println!("\n  Available support for '{}':", proj_title);
                    println!("    {}", Self::format_loader_support(&support));
                    println!();
                }
                if loader.is_none() {
                    println!("  Hint: install a loader first, or specify --loader manually");
                }
                return Err(format!("No versions found for {proj_title}{extra}"));
            }

            let mut versions_arr = versions.as_array().unwrap().clone();
            // Sort: loader match first, then release > beta > alpha, then newest publish date
            versions_arr.sort_by(|a, b| {
                let a_match = loader.as_ref().is_none_or(|l| {
                    a["loaders"].as_array().is_some_and(|arr| {
                        arr.iter().any(|v| {
                            v.as_str()
                                .is_some_and(|s| s.to_lowercase() == l.to_lowercase())
                        })
                    })
                });
                let b_match = loader.as_ref().is_none_or(|l| {
                    b["loaders"].as_array().is_some_and(|arr| {
                        arr.iter().any(|v| {
                            v.as_str()
                                .is_some_and(|s| s.to_lowercase() == l.to_lowercase())
                        })
                    })
                });
                let chan_rank = |v: &serde_json::Value| match v["version_type"].as_str() {
                    Some("release") => 2u8,
                    Some("beta") => 1u8,
                    _ => 0u8,
                };
                b_match
                    .cmp(&a_match)
                    .then_with(|| chan_rank(b).cmp(&chan_rank(a)))
                    .then_with(|| {
                        b["date_published"]
                            .as_str()
                            .unwrap_or("")
                            .cmp(a["date_published"].as_str().unwrap_or(""))
                    })
            });
            versions_arr[0].clone()
        };

        let ver_num = target["version_number"]
            .as_str()
            .unwrap_or(target["id"].as_str().unwrap_or("?"));
        let mc_str = target["game_versions"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_else(|| "?".to_string());
        let loaders_str = target["loaders"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_else(|| "?".to_string());

        if let Some(ref l) = loader {
            let has_loader = target["loaders"].as_array().is_some_and(|arr| {
                arr.iter().any(|v| {
                    v.as_str()
                        .is_some_and(|s| s.to_lowercase() == l.to_lowercase())
                })
            });
            if !has_loader {
                crate::warn_msg!(
                    "Note: selected version uses loader '{}', not '{}'",
                    loaders_str,
                    l
                );
            }
        }

        crate::info!("Installing {}...", proj_title);
        println!("    Mod version:   {}", ver_num);
        println!("    Game versions: {}", mc_str);
        println!("    Loaders:       {}", loaders_str);

        // Check dependencies
        self.check_dependencies(
            &target,
            mc_version,
            loader.as_deref(),
            dependencies,
            visiting,
        )?;

        let dest_dir = self.mods_dir(mc_version);
        let l = if loader.is_some() {
            format!("{} {}", proj_title, ver_num)
        } else {
            proj_title.to_string()
        };
        let paths = modrinth::download_version_files(&target, &dest_dir, &l)
            .map_err(|error| format!("Mod installation failed: {error}"))?;
        let total_size: u64 = paths
            .iter()
            .filter_map(|p| p.metadata().ok().map(|m| m.len()))
            .sum();
        crate::success!(
            "Installed {} file(s) ({:.1} KB) -> {}",
            paths.len(),
            total_size as f64 / 1024.0,
            dest_dir.display()
        );

        visiting.remove(project_id);
        Ok((paths, target, project))
    }

    /// Check and display mod dependencies.
    fn check_dependencies(
        &self,
        version_data: &serde_json::Value,
        mc_version: &str,
        loader: Option<&str>,
        dependencies: DependencyMode,
        visiting: &mut std::collections::HashSet<String>,
    ) -> Result<(), String> {
        let deps: Vec<&serde_json::Value> = version_data["dependencies"]
            .as_array()
            .map(|arr| arr.iter().filter(|d| d["project_id"].is_string()).collect())
            .unwrap_or_default();

        if deps.is_empty() || dependencies == DependencyMode::Skip {
            return Ok(());
        }

        let dest_dir = self.mods_dir(mc_version);
        let mut existing_jars: Vec<String> = Vec::new();
        let mut installed_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        if let Ok(entries) = std::fs::read_dir(&dest_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if !name.ends_with(".jar")
                    || name.ends_with("-sources.jar")
                    || name.ends_with("-javadoc.jar")
                    || name.ends_with(".disabled")
                {
                    continue;
                }
                if let Some(id) = read_mod_id(&entry.path()) {
                    installed_ids.insert(id);
                }
                existing_jars.push(name);
            }
        }

        let mut required_missing: Vec<(String, String, String, String)> = Vec::new();
        let mut optional_list: Vec<(String, String, String, String, bool)> = Vec::new();

        for dep in &deps {
            let dep_pid = dep["project_id"].as_str().unwrap_or("");
            let dep_type = dep["dependency_type"].as_str().unwrap_or("required");

            let dep_proj = modrinth::get_project_result(dep_pid)
                .map_err(|error| format!("Cannot resolve dependency {dep_pid}: {error}"))?;
            let dep_title = dep_proj["title"].as_str().unwrap_or(dep_pid);
            let dep_slug = dep_proj["slug"].as_str().unwrap_or(dep_pid);

            let base_mc = crate::instance::instance_base(&self.game_dir, mc_version);
            let dep_versions = modrinth::get_project_versions_result(
                dep_pid,
                loader.map(|l| vec![l.to_string()]).as_deref(),
                Some(&[base_mc]),
            )
            .map_err(|error| format!("Cannot list versions for dependency {dep_pid}: {error}"))?;

            let (dep_ver_num, dep_mc) = if let Some(arr) = dep_versions.as_array() {
                if arr.is_empty() {
                    ("(no matching version)".to_string(), "?".to_string())
                } else {
                    let best = &arr[0];
                    (
                        best["version_number"]
                            .as_str()
                            .unwrap_or(best["id"].as_str().unwrap_or("?"))
                            .to_string(),
                        best["game_versions"]
                            .as_array()
                            .map(|gv| {
                                gv.iter()
                                    .filter_map(|v| v.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            })
                            .unwrap_or_else(|| "?".to_string()),
                    )
                }
            } else {
                ("(no matching version)".to_string(), "?".to_string())
            };

            let dep_key_lower = dep_slug.to_lowercase();
            let dep_title_lower = dep_title.to_lowercase().replace(' ', "_");
            let present = installed_ids.contains(&dep_key_lower)
                || installed_ids.contains(&dep_title_lower)
                || existing_jars
                    .iter()
                    .any(|name| jar_matches_slug(name, &dep_key_lower));

            match dep_type {
                "required" => {
                    if present {
                        crate::info!("[dep: required] {} -- already installed", dep_title);
                    } else {
                        required_missing.push((
                            dep_title.to_string(),
                            dep_slug.to_string(),
                            dep_ver_num,
                            dep_mc,
                        ));
                    }
                }
                "incompatible" => {
                    crate::warn_msg!(
                        "[dep: incompatible] {} must not be installed alongside this mod",
                        dep_title
                    );
                }
                "embedded" => {
                    crate::info!("[dep: embedded] {} is bundled with this mod", dep_title);
                }
                _ => {
                    if present {
                        crate::info!("[dep: optional] {} -- already installed", dep_title);
                    }
                    optional_list.push((
                        dep_title.to_string(),
                        dep_slug.to_string(),
                        dep_ver_num,
                        dep_mc,
                        present,
                    ));
                }
            }
        }

        if required_missing.is_empty() && optional_list.is_empty() {
            return Ok(());
        }

        println!();
        crate::log::header("Dependencies");

        if !required_missing.is_empty() {
            println!("  \x1b[1m\x1b[91m[ MUST INSTALL ] Required dependencies:\x1b[0m");
            for (title, slug, ver, mc) in &required_missing {
                println!("    \x1b[91m- {}\x1b[0m", title);
                println!("      slug:    {}", slug);
                println!("      version: {}  (MC: {})", ver, mc);
                print!(
                    "      install: hot-rs-launcher install-mod {} -v {}",
                    slug, mc_version
                );
                if let Some(l) = loader {
                    print!(" --loader {}", l);
                }
                println!();
            }
        }

        if !optional_list.is_empty() {
            println!("  \x1b[1m\x1b[93m[ RECOMMENDED ] Optional dependencies:\x1b[0m");
            for (title, slug, ver, mc, present) in &optional_list {
                let mark = if *present {
                    "\x1b[92m[installed]\x1b[0m "
                } else {
                    ""
                };
                println!("    {}{}", mark, title);
                println!("      slug:    {}", slug);
                println!("      version: {}  (MC: {})", ver, mc);
                print!(
                    "      install: hot-rs-launcher install-mod {} -v {}",
                    slug, mc_version
                );
                if let Some(l) = loader {
                    print!(" --loader {}", l);
                }
                println!();
            }
        }

        if !required_missing.is_empty() {
            crate::warn_msg!(
                "{} required dependency(ies) missing. Install them first, or the mod may not load.",
                required_missing.len()
            );

            let install_required = match dependencies {
                DependencyMode::Auto => true,
                DependencyMode::Ask => {
                    use std::io::IsTerminal;
                    if std::io::stdin().is_terminal() {
                        print!("\n  Auto-install missing dependencies? [y/N]: ");
                        use std::io::{self, Write};
                        io::stdout().flush().ok();
                        let mut answer = String::new();
                        io::stdin().read_line(&mut answer).is_ok()
                            && matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
                    } else {
                        println!(
                            "  Hint: re-run with --yes to install required dependencies automatically."
                        );
                        false
                    }
                }
                DependencyMode::Skip => false,
            };
            if install_required {
                for (title, slug, _ver, _mc) in &required_missing {
                    crate::info!("Installing dependency: {} ({})", title, slug);
                    self.install_inner(
                        slug,
                        mc_version,
                        loader,
                        None,
                        DependencyMode::Auto,
                        visiting,
                    )?;
                    crate::success!("Installed: {}", title);
                }
            }
        }
        println!();
        Ok(())
    }

    /// List installed mods for a version.
    fn mod_entries(
        &self,
        version: &str,
    ) -> impl Iterator<Item = (std::fs::DirEntry, String, bool)> {
        std::fs::read_dir(self.mods_dir(version))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let enabled = name.ends_with(".jar");
                if !(enabled || name.ends_with(".jar.disabled"))
                    || !entry.file_type().ok()?.is_file()
                {
                    return None;
                }
                Some((entry, name, enabled))
            })
    }

    /// The instance library only needs counts. Skip size lookups and sorting.
    pub fn mod_counts(&self, version: &str) -> (usize, usize) {
        self.mod_entries(version)
            .fold((0, 0), |(on, off), (_, _, enabled)| {
                if enabled {
                    (on + 1, off)
                } else {
                    (on, off + 1)
                }
            })
    }

    pub fn list_mods(&self, mc_version: &str) -> Vec<(String, bool, u64)> {
        let mut entries: Vec<_> = self.mod_entries(mc_version).collect();
        entries.sort_unstable_by(|a, b| a.1.cmp(&b.1));
        entries
            .into_iter()
            .map(|(entry, mut name, enabled)| {
                if !enabled {
                    name.truncate(name.len() - ".disabled".len())
                }
                (
                    name,
                    enabled,
                    entry.metadata().map(|m| m.len()).unwrap_or(0),
                )
            })
            .collect()
    }

    /// An exact filename wins; fuzzy queries must identify exactly one regular file.
    fn find_mod(&self, query: &str, mc_version: &str, enabled: Option<bool>) -> Option<PathBuf> {
        if crate::util::validate_component(query).is_err() {
            return None;
        }
        let candidates: Vec<_> = std::fs::read_dir(self.mods_dir(mc_version))
            .ok()?
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .map(|entry| entry.path())
            .filter(|path| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                match enabled {
                    Some(true) => name.ends_with(".jar"),
                    Some(false) => name.ends_with(".jar.disabled"),
                    None => name.ends_with(".jar") || name.ends_with(".jar.disabled"),
                }
            })
            .collect();
        let exact: Vec<_> = candidates
            .iter()
            .filter(|path| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                name == query
                    || name == format!("{query}.jar")
                    || name == format!("{query}.jar.disabled")
            })
            .collect();
        if exact.len() == 1 {
            return Some(exact[0].clone());
        }
        let matches: Vec<_> = candidates
            .iter()
            .filter(|path| {
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query.to_lowercase())
            })
            .collect();
        if matches.len() == 1 {
            return Some(matches[0].clone());
        }
        if matches.len() > 1 {
            crate::warn_msg!(
                "Ambiguous mod query '{query}'; use an exact filename. No files changed."
            );
        }
        None
    }

    pub fn disable_mod(&self, slug: &str, mc_version: &str) -> bool {
        let Some(source) = self.find_mod(slug, mc_version, Some(true)) else {
            return false;
        };
        let dest = source.with_file_name(format!(
            "{}.disabled",
            source.file_name().unwrap_or_default().to_string_lossy()
        ));
        !dest.exists() && std::fs::rename(source, dest).is_ok()
    }

    pub fn enable_mod(&self, slug: &str, mc_version: &str) -> bool {
        let Some(source) = self.find_mod(slug, mc_version, Some(false)) else {
            return false;
        };
        let dest = source.with_extension("");
        !dest.exists() && std::fs::rename(source, dest).is_ok()
    }

    /// Batch-enable or batch-disable every mod in an instance (skips conflicts).
    pub fn set_all_mods_enabled(&self, mc_version: &str, enable: bool) -> usize {
        let mods_dir = self.mods_dir(mc_version);
        let Ok(entries) = std::fs::read_dir(&mods_dir) else {
            return 0;
        };
        let mut changed = 0usize;
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if enable && name.ends_with(".jar.disabled") {
                let dest = path.with_extension("");
                if !dest.exists() && std::fs::rename(&path, &dest).is_ok() {
                    changed += 1;
                }
            } else if !enable && name.ends_with(".jar") {
                let dest = path.with_file_name(format!("{name}.disabled"));
                if !dest.exists() && std::fs::rename(&path, &dest).is_ok() {
                    changed += 1;
                }
            }
        }
        changed
    }

    pub fn uninstall_mod(&self, slug: &str, mc_version: &str) -> Vec<String> {
        let Some(source) = self.find_mod(slug, mc_version, None) else {
            return Vec::new();
        };
        if std::fs::remove_file(&source).is_ok() {
            vec![source
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mod_lifecycle_and_ambiguous_queries() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ModManager::new(dir.path());
        let mods = manager.mods_dir("1.21.4");
        std::fs::create_dir_all(&mods).unwrap();
        for name in ["sodium.jar", "sodium-extra.jar"] {
            std::fs::write(mods.join(name), b"fixture").unwrap();
        }
        assert!(!manager.disable_mod("sod", "1.21.4"));
        assert!(manager.uninstall_mod("sod", "1.21.4").is_empty());
        assert!(manager.disable_mod("sodium.jar", "1.21.4"));
        assert!(mods.join("sodium.jar.disabled").exists());
        assert!(manager.enable_mod("sodium.jar.disabled", "1.21.4"));
        assert_eq!(
            manager.uninstall_mod("sodium.jar", "1.21.4"),
            vec!["sodium.jar"]
        );
        assert!(mods.join("sodium-extra.jar").exists());
        assert!(manager.uninstall_mod("../outside", "1.21.4").is_empty());
    }
    #[test]
    fn listing_does_not_create_directories() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ModManager::new(dir.path());
        assert!(manager.list_mods("1.21.4").is_empty());
        assert!(!dir.path().join("versions").exists());
    }

    #[test]
    fn mods_require_a_loader_before_any_network_call() {
        let dir = tempfile::tempdir().unwrap();
        let manager = ModManager::new(dir.path());
        let error = manager
            .install_with("sodium", "1.21.4", None, None, DependencyMode::Skip)
            .unwrap_err();
        assert!(error.contains("No mod loader"), "{error}");
        assert!(!dir.path().join("versions").exists());
    }

    #[test]
    fn dependency_matching_requires_a_separator() {
        assert!(!jar_matches_slug("sodium-fabric-0.5.8.jar", "sodium"));
        assert!(jar_matches_slug("sodium-0.5.8.jar", "sodium"));
        assert!(jar_matches_slug("sodium.jar", "sodium"));
        assert!(!jar_matches_slug("sodium_extra.jar", "sodium"));
        assert!(!jar_matches_slug("sodium-extra.jar", "sodium"));
        assert!(!jar_matches_slug("not-sodium.jar", "sodium"));
        assert!(!jar_matches_slug("", "sodium"));
    }
}
