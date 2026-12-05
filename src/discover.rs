//! Modrinth discovery (search, browse, project detail, dependency resolution,
//! smart version recommendation) and exact-version installs across mods,
//! resource packs, shaders, data packs, and modpacks.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde::Serialize;

use crate::content::{ContentManager, ShaderLoaderStatus, ShaderSupport};
use crate::modrinth;

pub const PAGE_SIZE: u32 = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiscoverKind {
    #[default]
    Mods,
    ResourcePacks,
    Shaders,
    DataPacks,
    Modpacks,
}

impl DiscoverKind {
    pub const ALL: [DiscoverKind; 5] = [
        Self::Mods,
        Self::ResourcePacks,
        Self::Shaders,
        Self::DataPacks,
        Self::Modpacks,
    ];

    pub fn project_type(self) -> &'static str {
        match self {
            Self::Mods => "mod",
            Self::ResourcePacks => "resourcepack",
            Self::Shaders => "shader",
            Self::DataPacks => "datapack",
            Self::Modpacks => "modpack",
        }
    }

    pub fn from_project_type(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mod" | "mods" => Some(Self::Mods),
            "resourcepack" | "resourcepacks" | "resource-pack" => Some(Self::ResourcePacks),
            "shader" | "shaders" => Some(Self::Shaders),
            "datapack" | "datapacks" | "data-pack" => Some(Self::DataPacks),
            "modpack" | "modpacks" => Some(Self::Modpacks),
            _ => None,
        }
    }

    pub fn modrinth_path(self) -> &'static str {
        self.project_type()
    }

    pub fn title(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::Mods, false) => "Mods",
            (Self::Mods, true) => "模组",
            (Self::ResourcePacks, false) => "Resource packs",
            (Self::ResourcePacks, true) => "资源包",
            (Self::Shaders, false) => "Shaders",
            (Self::Shaders, true) => "光影包",
            (Self::DataPacks, false) => "Data packs",
            (Self::DataPacks, true) => "数据包",
            (Self::Modpacks, false) => "Modpacks",
            (Self::Modpacks, true) => "整合包",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|k| *k == self).unwrap_or(0)
    }

    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn previous(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// Compatibility classification for a version against the target instance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchLevel {
    Exact,
    Compatible,
    Mismatch,
    #[default]
    Any,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChannelFilter {
    #[default]
    All,
    Release,
    BetaAndUp,
}

impl ChannelFilter {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "release" | "stable" => Self::Release,
            "beta" | "beta+" => Self::BetaAndUp,
            _ => Self::All,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Release,
            Self::Release => Self::BetaAndUp,
            Self::BetaAndUp => Self::All,
        }
    }

    pub fn matches(self, version_type: &str) -> bool {
        match self {
            Self::All => true,
            Self::Release => version_type.eq_ignore_ascii_case("release"),
            Self::BetaAndUp => {
                version_type.eq_ignore_ascii_case("release")
                    || version_type.eq_ignore_ascii_case("beta")
            }
        }
    }

    pub fn label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::All, false) => "All channels",
            (Self::All, true) => "全部渠道",
            (Self::Release, false) => "Release",
            (Self::Release, true) => "仅正式版",
            (Self::BetaAndUp, false) => "Release+Beta",
            (Self::BetaAndUp, true) => "正式+测试",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DetailSort {
    #[default]
    Recommended,
    Newest,
    Downloads,
}

impl DetailSort {
    pub fn next(self) -> Self {
        match self {
            Self::Recommended => Self::Newest,
            Self::Newest => Self::Downloads,
            Self::Downloads => Self::Recommended,
        }
    }

    pub fn label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::Recommended, false) => "Smart Recommend",
            (Self::Recommended, true) => "智能推荐",
            (Self::Newest, false) => "Newest",
            (Self::Newest, true) => "最新发布",
            (Self::Downloads, false) => "Downloads",
            (Self::Downloads, true) => "最多下载",
        }
    }
}

/// Resolved dependency entry for a specific version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProjectDependency {
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub slug: Option<String>,
    pub title: String,
    /// `required`, `optional`, `incompatible`, or `embedded`.
    pub dependency_type: String,
    pub installed: bool,
}

/// One downloadable release of a Modrinth project, annotated with compatibility
/// and smart-recommendation scoring.
#[derive(Clone, Debug, Serialize)]
pub struct VersionDetail {
    pub id: String,
    pub name: String,
    pub version_number: String,
    pub version_type: String,
    pub date_published: String,
    pub downloads: u64,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub filename: String,
    pub file_size: u64,
    pub dependencies: Vec<ProjectDependency>,
    pub changelog: String,
    pub score: i32,
    pub recommended: bool,
    pub mc_match: MatchLevel,
    pub loader_match: MatchLevel,
    pub reasons_en: Vec<String>,
    pub reasons_zh: Vec<String>,
}

impl VersionDetail {
    pub fn is_compatible_for_target(&self) -> bool {
        self.mc_match != MatchLevel::Mismatch && self.loader_match != MatchLevel::Mismatch
    }

    pub fn reasons(&self, chinese: bool) -> &[String] {
        if chinese {
            &self.reasons_zh
        } else {
            &self.reasons_en
        }
    }

    pub fn required_deps(&self) -> impl Iterator<Item = &ProjectDependency> {
        self.dependencies
            .iter()
            .filter(|d| d.dependency_type == "required")
    }

    pub fn missing_required_count(&self) -> usize {
        self.required_deps().filter(|d| !d.installed).count()
    }

    pub fn incompatible_installed(&self) -> Vec<&ProjectDependency> {
        self.dependencies
            .iter()
            .filter(|d| d.dependency_type == "incompatible" && d.installed)
            .collect()
    }
}

/// Full Modrinth project detail view shared by CLI `detail` and the TUI detail
/// page (HMCL/PCL2-style version browser + smart recommendation).
#[derive(Clone, Debug, Serialize)]
pub struct ProjectDetail {
    pub id: String,
    pub slug: String,
    pub project_type: String,
    pub title: String,
    pub description: String,
    pub categories: Vec<String>,
    pub downloads: u64,
    pub followers: u64,
    pub license: String,
    pub client_side: String,
    pub server_side: String,
    pub updated: String,
    pub source_url: Option<String>,
    pub issues_url: Option<String>,
    pub wiki_url: Option<String>,
    pub project_url: String,
    pub supported_loaders: Vec<String>,
    pub supported_mc_versions: Vec<String>,
    pub installed_version: Option<String>,
    pub target_mc: Option<String>,
    pub target_loader: Option<String>,
    pub recommended_version_id: Option<String>,
    pub versions: Vec<VersionDetail>,
}

impl ProjectDetail {
    pub fn kind(&self) -> Option<DiscoverKind> {
        DiscoverKind::from_project_type(&self.project_type)
    }

    pub fn recommended_version(&self) -> Option<&VersionDetail> {
        let id = self.recommended_version_id.as_deref()?;
        self.versions.iter().find(|v| v.id == id)
    }

    /// Filter and sort version indices cleanly for both CLI tables and the TUI
    /// version selector.
    pub fn filtered_versions(
        &self,
        mc_filter: Option<&str>,
        loader_filter: Option<&str>,
        channel: ChannelFilter,
        sort: DetailSort,
        compatible_only: bool,
    ) -> Vec<usize> {
        let mc_norm = mc_filter.map(str::trim).filter(|s| !s.is_empty());
        let loader_norm = loader_filter
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
        let mut indices: Vec<usize> = self
            .versions
            .iter()
            .enumerate()
            .filter(|(_, ver)| {
                if !channel.matches(&ver.version_type) {
                    return false;
                }
                if compatible_only && !ver.is_compatible_for_target() {
                    return false;
                }
                if let Some(mc) = mc_norm {
                    let exact = ver.game_versions.iter().any(|g| g.eq_ignore_ascii_case(mc));
                    if !exact {
                        return false;
                    }
                }
                if let Some(loader) = loader_norm {
                    let matched = ver.loaders.iter().any(|l| l.eq_ignore_ascii_case(loader))
                        || (loader.eq_ignore_ascii_case("quilt")
                            && ver.loaders.iter().any(|l| l.eq_ignore_ascii_case("fabric")));
                    if !matched {
                        return false;
                    }
                }
                true
            })
            .map(|(i, _)| i)
            .collect();

        indices.sort_by(|&a, &b| {
            let va = &self.versions[a];
            let vb = &self.versions[b];
            match sort {
                DetailSort::Recommended => vb
                    .recommended
                    .cmp(&va.recommended)
                    .then_with(|| vb.score.cmp(&va.score))
                    .then_with(|| vb.date_published.cmp(&va.date_published))
                    .then_with(|| vb.downloads.cmp(&va.downloads)),
                DetailSort::Newest => vb
                    .date_published
                    .cmp(&va.date_published)
                    .then_with(|| vb.score.cmp(&va.score)),
                DetailSort::Downloads => vb
                    .downloads
                    .cmp(&va.downloads)
                    .then_with(|| vb.date_published.cmp(&va.date_published)),
            }
        });
        indices
    }
}

/// Parse the `(major, minor)` branch from a Minecraft version string
/// (e.g. `"1.21.4"` -> `Some((1, 21))`, `"1.20"` -> `Some((1, 20))`).
pub fn mc_minor_branch(version: &str) -> Option<(u32, u32)> {
    let nums = crate::mod_manager::extract_version_numbers(version);
    if nums.len() >= 2 && nums[0] == 1 {
        Some((nums[0], nums[1]))
    } else {
        None
    }
}

fn loader_order_key(loader: &str) -> (u8, String) {
    let lower = loader.to_ascii_lowercase();
    let rank = match lower.as_str() {
        "fabric" => 0,
        "neoforge" => 1,
        "forge" => 2,
        "quilt" => 3,
        "iris" => 4,
        "optifine" => 5,
        "datapack" => 6,
        "minecraft" => 7,
        _ => 20,
    };
    (rank, lower)
}

fn clean_changelog(raw: &str) -> String {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Pure HMCL/PCL2-style builder that resolves dependency labels, computes
/// compatibility & smart recommendation scores, and picks the best candidate
/// version for the target instance. Fully testable offline.
pub fn build_project_detail(
    project: &serde_json::Value,
    raw_versions: &[serde_json::Value],
    dep_projects: &HashMap<String, serde_json::Value>,
    installed_projects: &HashMap<String, String>,
    target_mc: Option<&str>,
    target_loader: Option<&str>,
    shader_loaders: ShaderLoaderStatus,
) -> ProjectDetail {
    let id = project["id"].as_str().unwrap_or_default().to_string();
    let slug = project["slug"].as_str().unwrap_or(&id).to_string();
    let project_type = project["project_type"]
        .as_str()
        .unwrap_or("mod")
        .to_ascii_lowercase();
    let title = project["title"].as_str().unwrap_or(&slug).to_string();
    let description = project["description"].as_str().unwrap_or("").to_string();
    let categories: Vec<String> = project["categories"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let downloads = project["downloads"].as_u64().unwrap_or(0);
    let followers = project["followers"].as_u64().unwrap_or(0);
    let license = project["license"]["id"]
        .as_str()
        .or_else(|| project["license"]["name"].as_str())
        .unwrap_or("unknown")
        .to_string();
    let client_side = project["client_side"]
        .as_str()
        .unwrap_or("unknown")
        .to_string();
    let server_side = project["server_side"]
        .as_str()
        .unwrap_or("unknown")
        .to_string();
    let updated = project["updated"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(10)
        .collect::<String>();
    let source_url = project["source_url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from);
    let issues_url = project["issues_url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from);
    let wiki_url = project["wiki_url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from);
    let url_path = DiscoverKind::from_project_type(&project_type)
        .map(DiscoverKind::modrinth_path)
        .unwrap_or("project");
    let project_url = format!("https://modrinth.com/{url_path}/{slug}");

    let target_mc_clean = target_mc.map(str::trim).filter(|s| !s.is_empty());
    let target_loader_clean = target_loader
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));
    let target_branch = target_mc_clean.and_then(mc_minor_branch);
    let is_mod_like = project_type == "mod" || project_type == "modpack";
    let is_shader = project_type == "shader";
    let is_pack = project_type == "resourcepack" || project_type == "datapack";

    let mut loader_set: HashSet<String> = HashSet::new();
    let mut mc_set: HashSet<String> = HashSet::new();
    let mut versions = Vec::with_capacity(raw_versions.len());

    for raw in raw_versions {
        let vid = raw["id"].as_str().unwrap_or_default().to_string();
        let version_number = raw["version_number"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(&vid)
            .to_string();
        let name = raw["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(&version_number)
            .to_string();
        let version_type = raw["version_type"]
            .as_str()
            .unwrap_or("release")
            .to_ascii_lowercase();
        let date_published = raw["date_published"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(10)
            .collect::<String>();
        let ver_downloads = raw["downloads"].as_u64().unwrap_or(0);
        let game_versions: Vec<String> = raw["game_versions"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let loaders: Vec<String> = raw["loaders"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();

        for l in &loaders {
            loader_set.insert(l.clone());
        }
        for gv in &game_versions {
            mc_set.insert(gv.clone());
        }

        let primary = modrinth::primary_file(raw);
        let filename = primary
            .and_then(|f| f["filename"].as_str())
            .unwrap_or("")
            .to_string();
        let file_size = primary.and_then(|f| f["size"].as_u64()).unwrap_or(0);
        let changelog = clean_changelog(raw["changelog"].as_str().unwrap_or(""));

        let mut seen_deps: HashSet<(String, String)> = HashSet::new();
        let mut dependencies = Vec::new();
        for dep in raw["dependencies"].as_array().into_iter().flatten() {
            let dep_type = dep["dependency_type"]
                .as_str()
                .unwrap_or("optional")
                .to_ascii_lowercase();
            let dep_pid = dep["project_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from);
            let dep_vid = dep["version_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from);
            let dedup_key = (
                dep_pid
                    .clone()
                    .or_else(|| dep_vid.clone())
                    .unwrap_or_default(),
                dep_type.clone(),
            );
            if !dedup_key.0.is_empty() && !seen_deps.insert(dedup_key) {
                continue;
            }
            let resolved = dep_pid.as_deref().and_then(|pid| dep_projects.get(pid));
            let dep_slug = resolved.and_then(|p| p["slug"].as_str()).map(String::from);
            let dep_title = resolved
                .and_then(|p| p["title"].as_str())
                .map(String::from)
                .or_else(|| dep_slug.clone())
                .or_else(|| dep["file_name"].as_str().map(String::from))
                .or_else(|| dep_pid.clone())
                .unwrap_or_else(|| "unknown".into());
            let dep_installed = dep_pid
                .as_deref()
                .is_some_and(|pid| installed_projects.contains_key(pid))
                || dep_slug
                    .as_deref()
                    .is_some_and(|s| installed_projects.contains_key(&s.to_ascii_lowercase()));
            dependencies.push(ProjectDependency {
                project_id: dep_pid,
                version_id: dep_vid,
                slug: dep_slug,
                title: dep_title,
                dependency_type: dep_type,
                installed: dep_installed,
            });
        }
        // Sort dependencies: required -> incompatible -> optional -> embedded
        dependencies.sort_by_key(|d| match d.dependency_type.as_str() {
            "required" => 0u8,
            "incompatible" => 1u8,
            "optional" => 2u8,
            _ => 3u8,
        });

        // ── Smart recommendation scoring ─────────────────────────
        let mut score: i32 = 0;
        let mut reasons_en: Vec<String> = Vec::new();
        let mut reasons_zh: Vec<String> = Vec::new();

        let mc_match = match target_mc_clean {
            Some(mc) => {
                if game_versions.iter().any(|g| g.eq_ignore_ascii_case(mc)) {
                    score += 1000;
                    reasons_en.push(format!("Exact MC {mc}"));
                    reasons_zh.push(format!("精确适配 MC {mc}"));
                    MatchLevel::Exact
                } else if let Some(tb) = target_branch {
                    if game_versions.iter().any(|g| mc_minor_branch(g) == Some(tb)) {
                        score += if is_pack || is_shader { 420 } else { 200 };
                        reasons_en.push(format!("Same {}.{} branch", tb.0, tb.1));
                        reasons_zh.push(format!("同 {}.{} 大版本兼容", tb.0, tb.1));
                        MatchLevel::Compatible
                    } else {
                        score -= 500;
                        MatchLevel::Mismatch
                    }
                } else {
                    score -= 500;
                    MatchLevel::Mismatch
                }
            }
            None => MatchLevel::Any,
        };

        let loader_match = if is_mod_like {
            match target_loader_clean {
                Some(loader) => {
                    if loaders.iter().any(|l| l.eq_ignore_ascii_case(loader)) {
                        score += 600;
                        reasons_en.push(format!("Matches {loader}"));
                        reasons_zh.push(format!("匹配 {loader} 加载器"));
                        MatchLevel::Exact
                    } else if loader.eq_ignore_ascii_case("quilt")
                        && loaders.iter().any(|l| l.eq_ignore_ascii_case("fabric"))
                    {
                        score += 420;
                        reasons_en.push("Fabric (Quilt-compatible)".into());
                        reasons_zh.push("Fabric（Quilt 兼容）".into());
                        MatchLevel::Compatible
                    } else {
                        score -= 450;
                        MatchLevel::Mismatch
                    }
                }
                None => MatchLevel::Any,
            }
        } else if is_shader {
            let support = ShaderSupport::from_labels(loaders.iter().map(String::as_str));
            if shader_loaders.iris && support.iris {
                score += 500 + if support.optifine { 80 } else { 0 };
                reasons_en.push("Matches installed Iris".into());
                reasons_zh.push("匹配已安装的 Iris".into());
                MatchLevel::Exact
            } else if shader_loaders.optifine && support.optifine {
                score += 460 + if support.iris { 60 } else { 0 };
                reasons_en.push("Matches installed OptiFine".into());
                reasons_zh.push("匹配已安装的 OptiFine".into());
                MatchLevel::Exact
            } else if (shader_loaders.iris && !support.iris && support.optifine)
                || (shader_loaders.optifine && !support.optifine && support.iris)
            {
                score -= 220;
                MatchLevel::Mismatch
            } else if support.iris && support.optifine {
                score += 240;
                reasons_en.push("Iris + OptiFine".into());
                reasons_zh.push("同时支持 Iris + OptiFine".into());
                MatchLevel::Any
            } else if support.iris {
                score += 180;
                reasons_en.push("Supports Iris".into());
                reasons_zh.push("支持 Iris".into());
                MatchLevel::Any
            } else if support.optifine {
                score += 120;
                reasons_en.push("Supports OptiFine".into());
                reasons_zh.push("支持 OptiFine".into());
                MatchLevel::Any
            } else {
                MatchLevel::Any
            }
        } else {
            MatchLevel::Any
        };

        match version_type.as_str() {
            "release" => {
                score += 150;
                reasons_en.push("Stable release".into());
                reasons_zh.push("正式稳定版".into());
            }
            "beta" => {
                score += 60;
                reasons_en.push("Beta build".into());
                reasons_zh.push("测试版 (Beta)".into());
            }
            _ => {
                reasons_en.push("Alpha build".into());
                reasons_zh.push("早期版 (Alpha)".into());
            }
        }

        let satisfied_req = dependencies
            .iter()
            .filter(|d| d.dependency_type == "required" && d.installed)
            .count();
        if satisfied_req > 0 {
            score += (satisfied_req as i32 * 20).min(80);
            reasons_en.push(format!("{satisfied_req} dep(s) installed"));
            reasons_zh.push(format!("{satisfied_req} 个前置已安装"));
        }
        let incompat = dependencies
            .iter()
            .filter(|d| d.dependency_type == "incompatible" && d.installed)
            .count();
        if incompat > 0 {
            score -= 350;
            reasons_en.push(format!("{incompat} conflict(s) installed"));
            reasons_zh.push(format!("与 {incompat} 个已安装模组冲突"));
        }

        versions.push(VersionDetail {
            id: vid,
            name,
            version_number,
            version_type,
            date_published,
            downloads: ver_downloads,
            game_versions,
            loaders,
            filename,
            file_size,
            dependencies,
            changelog,
            score,
            recommended: false,
            mc_match,
            loader_match,
            reasons_en,
            reasons_zh,
        });
    }

    // Sort initially by smart score descending, then newest publish date, then downloads.
    versions.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.date_published.cmp(&a.date_published))
            .then_with(|| b.downloads.cmp(&a.downloads))
    });

    // Pick #1 recommended candidate only if it actually fits the target instance.
    let mut recommended_version_id = None;
    if let Some(best) = versions.iter_mut().find(|v| {
        let mc_ok = match target_mc_clean {
            Some(_) => {
                v.mc_match == MatchLevel::Exact
                    || ((is_pack || is_shader) && v.mc_match == MatchLevel::Compatible)
            }
            None => true,
        };
        let loader_ok = if is_mod_like && target_loader_clean.is_some() {
            v.loader_match == MatchLevel::Exact || v.loader_match == MatchLevel::Compatible
        } else {
            v.loader_match != MatchLevel::Mismatch
        };
        mc_ok && loader_ok
    }) {
        best.recommended = true;
        recommended_version_id = Some(best.id.clone());
    }

    let mut supported_loaders: Vec<String> = loader_set.into_iter().collect();
    supported_loaders.sort_by_key(|l| loader_order_key(l));

    let mut supported_mc_versions: Vec<String> = mc_set.into_iter().collect();
    supported_mc_versions.sort_by(|a, b| {
        let an = crate::mod_manager::extract_version_numbers(a);
        let bn = crate::mod_manager::extract_version_numbers(b);
        bn.cmp(&an).then_with(|| b.cmp(a))
    });

    let installed_version = installed_projects
        .get(&id)
        .or_else(|| installed_projects.get(&slug.to_ascii_lowercase()))
        .cloned();

    ProjectDetail {
        id,
        slug,
        project_type,
        title,
        description,
        categories,
        downloads,
        followers,
        license,
        client_side,
        server_side,
        updated,
        source_url,
        issues_url,
        wiki_url,
        project_url,
        supported_loaders,
        supported_mc_versions,
        installed_version,
        target_mc: target_mc_clean.map(String::from),
        target_loader: target_loader_clean.map(String::from),
        recommended_version_id,
        versions,
    }
}

/// Fetch full Modrinth project detail, all versions, and batch-resolved
/// dependency titles/slugs, then rank versions for the given instance & loader.
pub fn fetch_project_detail(
    game_dir: &Path,
    slug_or_id: &str,
    instance: Option<&str>,
    preferred_loader: Option<&str>,
) -> Result<ProjectDetail, String> {
    let project = modrinth::get_project_result(slug_or_id)?;
    let project_id = project["id"].as_str().unwrap_or(slug_or_id);
    let raw_versions_val = modrinth::get_project_versions_result(project_id, None, None)?;
    let raw_versions = raw_versions_val.as_array().cloned().unwrap_or_default();

    // Collect every unique dependency project_id across versions and batch-resolve in 1 HTTP call.
    let mut dep_ids: Vec<String> = raw_versions
        .iter()
        .flat_map(|v| v["dependencies"].as_array().into_iter().flatten())
        .filter_map(|d| d["project_id"].as_str())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    dep_ids.sort();
    let dep_projects = if dep_ids.is_empty() {
        HashMap::new()
    } else {
        modrinth::get_projects_batch(&dep_ids).unwrap_or_default()
    };

    let target_mc = instance.map(|id| crate::instance::instance_base(game_dir, id));
    let target_loader = preferred_loader
        .filter(|l| !l.trim().is_empty() && !l.eq_ignore_ascii_case("auto"))
        .map(String::from)
        .or_else(|| {
            instance.and_then(|id| {
                crate::instance::InstanceManager::new(game_dir)
                    .loaders(id)
                    .into_iter()
                    .next()
            })
        });

    let mut installed_projects = instance
        .and_then(|id| crate::update::installed_projects(game_dir, id).ok())
        .unwrap_or_default();
    if let Some(inst) = instance {
        let manager = crate::mod_manager::ModManager::new(game_dir);
        let mods_dir = manager.mods_dir(inst);
        for (file, enabled, _) in manager.list_mods(inst) {
            if !enabled {
                continue;
            }
            if let Some(m) = crate::mod_manager::read_mod_meta(&mods_dir.join(&file)) {
                if let Some(mod_id) = m.id.filter(|s| !s.is_empty()) {
                    installed_projects
                        .entry(mod_id.to_ascii_lowercase())
                        .or_insert_with(|| m.version.filter(|v| !v.is_empty()).unwrap_or(file));
                }
            }
        }
    }

    let shader_loaders = instance
        .map(|id| ContentManager::new(game_dir).shader_loader_status(id))
        .unwrap_or_default();

    Ok(build_project_detail(
        &project,
        &raw_versions,
        &dep_projects,
        &installed_projects,
        target_mc.as_deref(),
        target_loader.as_deref(),
        shader_loaders,
    ))
}

/// Search or browse Modrinth. An empty query with the downloads sort is the
/// browse mode used by the TUI when a screen opens.
#[allow(clippy::too_many_arguments)]
pub fn search(
    kind: DiscoverKind,
    query: &str,
    sort: &str,
    page: u32,
    limit: u32,
    game_version: Option<&str>,
    loader: Option<&str>,
    category: Option<&str>,
) -> Result<serde_json::Value, String> {
    let mut facets = vec![serde_json::json!([format!(
        "project_type:{}",
        kind.project_type()
    )])];
    if matches!(kind, DiscoverKind::Mods | DiscoverKind::Modpacks) {
        if let Some(loader) = loader.filter(|value| !value.is_empty() && *value != "auto") {
            facets.push(serde_json::json!([format!(
                "categories:{}",
                loader.to_ascii_lowercase()
            )]));
        }
    }
    if let Some(category) = category.filter(|value| !value.is_empty()) {
        facets.push(serde_json::json!([format!(
            "categories:{}",
            category.to_ascii_lowercase()
        )]));
    }
    if let Some(game_version) = game_version.filter(|value| !value.is_empty()) {
        facets.push(serde_json::json!([format!("versions:{game_version}")]));
    }
    let sort = if query.trim().is_empty() {
        "downloads"
    } else {
        sort
    };
    let limit = limit.clamp(1, 50);
    let offset = page.saturating_mul(limit);
    modrinth::search_projects_result(query, sort, limit, offset, Some(&serde_json::json!(facets)))
}

/// Annotate mod search hits with installed state and version.
pub fn mark_installed_mods(value: &mut serde_json::Value, game_dir: &Path, mc_version: &str) {
    let Ok(installed) = crate::update::installed_projects(game_dir, mc_version) else {
        return;
    };
    if let Some(hits) = value["hits"].as_array_mut() {
        for hit in hits {
            if let Some(project_id) = hit["project_id"].as_str() {
                let version = installed.get(project_id);
                hit["_installed"] = serde_json::json!(version.is_some());
                if let Some(version) = version {
                    hit["_installed_version"] = serde_json::json!(version);
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ContentInstall {
    pub title: String,
    pub file: String,
    pub enabled: bool,
    pub support: ShaderSupport,
}

fn compatible_versions(slug: &str, mc_version: &str) -> Result<Vec<serde_json::Value>, String> {
    let versions =
        modrinth::get_project_versions_result(slug, None, Some(&[mc_version.to_string()]))?;
    Ok(versions.as_array().cloned().unwrap_or_default())
}

fn resolve_explicit_version(
    project_id: &str,
    title: &str,
    version_id: &str,
) -> Result<serde_json::Value, String> {
    if let Ok(ver) = modrinth::get_version_result(version_id) {
        if ver["project_id"]
            .as_str()
            .is_none_or(|pid| pid == project_id)
        {
            return Ok(ver);
        }
    }
    let all = modrinth::get_project_versions_result(project_id, None, None)?;
    all.as_array()
        .and_then(|arr| {
            arr.iter().find(|v| {
                v["id"].as_str() == Some(version_id)
                    || v["version_number"].as_str() == Some(version_id)
            })
        })
        .cloned()
        .ok_or_else(|| format!("Version '{version_id}' not found for {title}"))
}

fn project_title(project: &serde_json::Value, slug: &str) -> String {
    project["title"].as_str().unwrap_or(slug).to_string()
}

fn expect_project_type(
    project: &serde_json::Value,
    expected: &str,
    slug: &str,
) -> Result<(), String> {
    let actual = project["project_type"].as_str().unwrap_or("unknown");
    if actual != expected {
        return Err(format!(
            "'{slug}' is a {actual} project, not a {expected} project"
        ));
    }
    Ok(())
}

fn download_first_file(
    version: &serde_json::Value,
    dir: &Path,
    title: &str,
) -> Result<String, String> {
    let paths = modrinth::download_version_files(version, dir, title)
        .map_err(|error| format!("Download failed: {error}"))?;
    paths
        .first()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().to_string())
        .ok_or_else(|| "No downloadable file found".to_string())
}

/// Download a specific (or smart-recommended) Modrinth resource pack version.
pub fn install_resourcepack_version(
    game_dir: &Path,
    instance: &str,
    slug: &str,
    version_id: Option<&str>,
    enable: bool,
) -> Result<ContentInstall, String> {
    let project = modrinth::get_project_result(slug)?;
    expect_project_type(&project, "resourcepack", slug)?;
    let title = project_title(&project, slug);
    let project_id = project["id"].as_str().unwrap_or(slug);
    let base_mc = crate::instance::instance_base(game_dir, instance);
    let version = if let Some(vid) = version_id {
        resolve_explicit_version(project_id, &title, vid)?
    } else {
        let versions = compatible_versions(project_id, &base_mc)?;
        versions
            .into_iter()
            .next()
            .ok_or_else(|| format!("{title} has no version compatible with Minecraft {base_mc}"))?
    };
    let manager = ContentManager::new(game_dir);
    let dir = manager
        .resourcepacks_dir(instance)
        .map_err(|error| error.to_string())?;
    let file = download_first_file(&version, &dir, &title)?;
    let enabled = if enable {
        manager
            .set_resourcepack_enabled(instance, &file, true)
            .map_err(|error| error.to_string())?;
        true
    } else {
        false
    };
    Ok(ContentInstall {
        title,
        file,
        enabled,
        support: ShaderSupport::default(),
    })
}

fn shader_score(version: &serde_json::Value) -> u8 {
    let support = ShaderSupport::from_version(version);
    u8::from(support.iris) * 2 + u8::from(support.optifine)
}

/// Download a specific (or smart-recommended) Modrinth shader pack version,
/// preferring versions that support both Iris and OptiFine when no explicit
/// version is requested.
pub fn install_shader_version(
    game_dir: &Path,
    instance: &str,
    slug: &str,
    version_id: Option<&str>,
    enable: bool,
) -> Result<ContentInstall, String> {
    let project = modrinth::get_project_result(slug)?;
    expect_project_type(&project, "shader", slug)?;
    let title = project_title(&project, slug);
    let project_id = project["id"].as_str().unwrap_or(slug);
    let base_mc = crate::instance::instance_base(game_dir, instance);
    let version = if let Some(vid) = version_id {
        resolve_explicit_version(project_id, &title, vid)?
    } else {
        let versions = compatible_versions(project_id, &base_mc)?;
        versions
            .into_iter()
            .max_by(|a, b| {
                shader_score(a).cmp(&shader_score(b)).then_with(|| {
                    a["date_published"]
                        .as_str()
                        .unwrap_or("")
                        .cmp(b["date_published"].as_str().unwrap_or(""))
                })
            })
            .ok_or_else(|| format!("{title} has no version compatible with Minecraft {base_mc}"))?
    };
    let support = ShaderSupport::from_version(&version);
    let manager = ContentManager::new(game_dir);
    let dir = manager
        .shaderpacks_dir(instance)
        .map_err(|error| error.to_string())?;
    let file = download_first_file(&version, &dir, &title)?;
    manager
        .record_shader_meta(instance, &file, support, Some(&title), Some(slug))
        .map_err(|error| error.to_string())?;
    let enabled = if enable {
        manager
            .set_shader_enabled(instance, &file, true)
            .map_err(|error| error.to_string())?;
        true
    } else {
        false
    };
    Ok(ContentInstall {
        title,
        file,
        enabled,
        support,
    })
}

/// Download a Modrinth data pack (specific version or latest compatible) into
/// the instance's datapacks folder (routing to Paxi / OpenLoader when present).
pub fn install_datapack_version(
    game_dir: &Path,
    instance: &str,
    slug: &str,
    version_id: Option<&str>,
) -> Result<ContentInstall, String> {
    crate::util::validate_component(instance).map_err(|e| e.to_string())?;
    let project = modrinth::get_project_result(slug)?;
    expect_project_type(&project, "datapack", slug)?;
    let title = project_title(&project, slug);
    let project_id = project["id"].as_str().unwrap_or(slug);
    let base_mc = crate::instance::instance_base(game_dir, instance);
    let version = if let Some(vid) = version_id {
        resolve_explicit_version(project_id, &title, vid)?
    } else {
        let versions = compatible_versions(project_id, &base_mc)?;
        versions
            .into_iter()
            .next()
            .ok_or_else(|| format!("{title} has no version compatible with Minecraft {base_mc}"))?
    };
    let instance_dir = game_dir.join("versions").join(instance);
    let paxi_dir = instance_dir.join("config").join("paxi").join("datapacks");
    let openloader_dir = instance_dir.join("config").join("openloader").join("data");
    let dest_dir = if paxi_dir.is_dir() {
        paxi_dir
    } else if openloader_dir.is_dir() {
        openloader_dir
    } else {
        instance_dir.join("datapacks")
    };
    let file = download_first_file(&version, &dest_dir, &title)?;
    Ok(ContentInstall {
        title,
        file,
        enabled: true,
        support: ShaderSupport::default(),
    })
}

/// Download a Modrinth modpack `.mrpack` (specific version or newest) into
/// `<game_dir>/modpacks/` and import it as a new isolated instance.
pub fn install_modpack_version(
    game_dir: &Path,
    slug: &str,
    version_id: Option<&str>,
    name: Option<&str>,
) -> Result<crate::instance::ModpackImport, String> {
    let project = modrinth::get_project_result(slug)?;
    expect_project_type(&project, "modpack", slug)?;
    let title = project_title(&project, slug);
    let project_id = project["id"].as_str().unwrap_or(slug);
    let version = if let Some(vid) = version_id {
        resolve_explicit_version(project_id, &title, vid)?
    } else {
        let all = modrinth::get_project_versions_result(project_id, None, None)?;
        all.as_array()
            .and_then(|arr| arr.first())
            .cloned()
            .ok_or_else(|| format!("{title} has no published modpack versions"))?
    };
    let packs_dir = game_dir.join("modpacks");
    let file = download_first_file(&version, &packs_dir, &title)?;
    let archive = packs_dir.join(&file);
    crate::instance::InstanceManager::new(game_dir)
        .import_modpack_with_options(
            &archive,
            &crate::modpack::ModpackImportOptions {
                name: name.map(String::from),
                ..Default::default()
            },
        )
        .map_err(|error| error.to_string())
}

/// Summarize highest supported MC version per loader from a `ProjectDetail`.
pub fn summarize_detail_loaders(detail: &ProjectDetail) -> BTreeMap<String, (String, String)> {
    let mut map: BTreeMap<String, (Vec<u32>, String, String)> = BTreeMap::new();
    for ver in &detail.versions {
        for loader in &ver.loaders {
            let key = loader.to_ascii_lowercase();
            for gv in &ver.game_versions {
                let nums = crate::mod_manager::extract_version_numbers(gv);
                if nums.is_empty() {
                    continue;
                }
                let replace = map.get(&key).is_none_or(|(best, _, _)| nums > *best);
                if replace {
                    map.insert(key.clone(), (nums, gv.clone(), ver.version_number.clone()));
                }
            }
        }
    }
    map.into_iter()
        .map(|(k, (_, mc, vn))| (k, (mc, vn)))
        .collect()
}

/// The mod that provides Iris on this loader (Oculus on Forge).
pub fn shader_loader_mod(loader: &str) -> Option<(&'static str, &'static str)> {
    match loader {
        "fabric" | "quilt" | "neoforge" => Some(("iris", "Iris")),
        "forge" => Some(("oculus", "Oculus")),
        _ => None,
    }
}

/// Top optimization mods for this instance, newest/most downloaded first.
pub fn recommended_optimizations(
    game_dir: &Path,
    instance: &str,
    loader: Option<&str>,
    limit: u32,
) -> Result<Vec<serde_json::Value>, String> {
    let limit = limit.clamp(1, 30);
    let base_mc = crate::instance::instance_base(game_dir, instance);
    // Ask for a few extra results because Iris/Oculus are filtered out below.
    let mut value = search(
        DiscoverKind::Mods,
        "",
        "downloads",
        0,
        (limit + 4).min(50),
        Some(&base_mc),
        loader,
        Some("optimization"),
    )?;
    mark_installed_mods(&mut value, game_dir, instance);
    let mut hits = value["hits"].as_array().cloned().unwrap_or_default();
    // Iris/Oculus are shader loaders, not performance mods; they have their
    // own prompt in the shader flow.
    hits.retain(|hit| !matches!(hit["slug"].as_str(), Some("iris") | Some("oculus")));
    hits.truncate(limit as usize);
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_support_labels_cover_iris_and_optifine() {
        let both = ShaderSupport::from_labels(["iris", "optifine", "bloom"]);
        assert!(both.iris && both.optifine);
        assert_eq!(both.label(), "Iris + OptiFine");
        assert!(both.summary(false).contains("Iris"));

        let iris = ShaderSupport::from_labels(["Iris"]);
        assert!(iris.iris && !iris.optifine);
        assert_eq!(iris.label(), "Iris");

        let optifine = ShaderSupport::from_labels(["optifine"]);
        assert!(!optifine.iris && optifine.optifine);
        assert_eq!(optifine.label(), "OptiFine");

        let none = ShaderSupport::from_labels(["bloom"]);
        assert!(none.is_empty());
        assert_eq!(none.label(), "unknown");
    }

    #[test]
    fn shader_versions_prefer_both_loaders_then_iris() {
        let both = serde_json::json!({"loaders":["iris","optifine"],"date_published":"2024-01-01"});
        let iris = serde_json::json!({"loaders":["iris"],"date_published":"2024-06-01"});
        let optifine = serde_json::json!({"loaders":["optifine"],"date_published":"2024-06-01"});
        assert!(shader_score(&both) > shader_score(&iris));
        assert!(shader_score(&iris) > shader_score(&optifine));
        assert_eq!(shader_score(&both), 3);
    }

    #[test]
    fn shader_loader_mods_match_the_loader() {
        assert_eq!(shader_loader_mod("fabric"), Some(("iris", "Iris")));
        assert_eq!(shader_loader_mod("neoforge"), Some(("iris", "Iris")));
        assert_eq!(shader_loader_mod("forge"), Some(("oculus", "Oculus")));
        assert_eq!(shader_loader_mod("vanilla"), None);
    }

    #[test]
    fn smart_recommendation_prefers_exact_stable_build_and_resolves_deps() {
        let project = serde_json::json!({
            "id": "proj-sodium",
            "slug": "sodium",
            "project_type": "mod",
            "title": "Sodium",
            "description": "Fast rendering engine",
            "categories": ["optimization"],
            "downloads": 123456,
            "followers": 999,
            "license": {"id": "LGPL-3.0"},
            "client_side": "required",
            "server_side": "unsupported",
            "updated": "2025-02-01T12:00:00Z"
        });
        let versions = vec![
            serde_json::json!({
                "id": "v-alpha-new",
                "name": "Sodium 0.6.1-alpha",
                "version_number": "0.6.1-alpha",
                "version_type": "alpha",
                "date_published": "2025-02-05T00:00:00Z",
                "downloads": 500,
                "game_versions": ["1.21.4"],
                "loaders": ["fabric"],
                "files": [{"filename": "sodium-0.6.1-alpha.jar", "size": 1000, "primary": true}],
                "dependencies": [{"project_id": "dep-fapi", "dependency_type": "required"}]
            }),
            serde_json::json!({
                "id": "v-release-match",
                "name": "Sodium 0.6.0",
                "version_number": "0.6.0",
                "version_type": "release",
                "date_published": "2025-02-01T00:00:00Z",
                "downloads": 50000,
                "game_versions": ["1.21.4"],
                "loaders": ["fabric"],
                "files": [{"filename": "sodium-0.6.0.jar", "size": 2000, "primary": true}],
                "dependencies": [
                    {"project_id": "dep-fapi", "dependency_type": "required"},
                    {"project_id": "dep-modmenu", "dependency_type": "optional"}
                ]
            }),
            serde_json::json!({
                "id": "v-forge-wrong",
                "name": "Sodium NeoForge",
                "version_number": "0.6.0-neoforge",
                "version_type": "release",
                "date_published": "2025-02-06T00:00:00Z",
                "downloads": 60000,
                "game_versions": ["1.21.4"],
                "loaders": ["neoforge"],
                "files": [{"filename": "sodium-neoforge.jar", "size": 2000, "primary": true}],
                "dependencies": []
            }),
        ];
        let mut deps = HashMap::new();
        deps.insert(
            "dep-fapi".into(),
            serde_json::json!({"id": "dep-fapi", "slug": "fabric-api", "title": "Fabric API"}),
        );
        deps.insert(
            "dep-modmenu".into(),
            serde_json::json!({"id": "dep-modmenu", "slug": "modmenu", "title": "Mod Menu"}),
        );
        let mut installed = HashMap::new();
        installed.insert("dep-fapi".into(), "0.110.0".into());

        let detail = build_project_detail(
            &project,
            &versions,
            &deps,
            &installed,
            Some("1.21.4"),
            Some("fabric"),
            ShaderLoaderStatus::default(),
        );
        // Release matching MC + Fabric beats newer Alpha AND beats NeoForge build!
        assert_eq!(
            detail.recommended_version_id.as_deref(),
            Some("v-release-match")
        );
        let best = detail.recommended_version().unwrap();
        assert!(best.recommended);
        assert_eq!(best.mc_match, MatchLevel::Exact);
        assert_eq!(best.loader_match, MatchLevel::Exact);
        assert_eq!(best.dependencies.len(), 2);
        assert_eq!(best.dependencies[0].title, "Fabric API");
        assert!(best.dependencies[0].installed);
        assert_eq!(best.dependencies[1].title, "Mod Menu");
        assert!(!best.dependencies[1].installed);

        // Compatible-only filter hides the NeoForge build.
        let compat = detail.filtered_versions(
            None,
            None,
            ChannelFilter::All,
            DetailSort::Recommended,
            true,
        );
        assert_eq!(compat.len(), 2);
        assert_eq!(detail.versions[compat[0]].id, "v-release-match");
    }

    #[test]
    fn quilt_loader_accepts_fabric_mod_and_never_falsely_recommends_mismatch() {
        let project = serde_json::json!({
            "id": "p1", "slug": "lithium", "project_type": "mod", "title": "Lithium"
        });
        let versions = vec![serde_json::json!({
            "id": "v-fab",
            "version_number": "0.14.0",
            "version_type": "release",
            "date_published": "2025-01-10T00:00:00Z",
            "game_versions": ["1.21.4"],
            "loaders": ["fabric"],
            "files": [{"filename": "lithium.jar", "size": 512, "primary": true}],
            "dependencies": []
        })];
        let detail_quilt = build_project_detail(
            &project,
            &versions,
            &HashMap::new(),
            &HashMap::new(),
            Some("1.21.4"),
            Some("quilt"),
            ShaderLoaderStatus::default(),
        );
        assert_eq!(
            detail_quilt.recommended_version_id.as_deref(),
            Some("v-fab")
        );
        assert_eq!(
            detail_quilt.versions[0].loader_match,
            MatchLevel::Compatible
        );

        // Against Forge 1.21.4, Fabric-only mod must NOT be recommended.
        let detail_forge = build_project_detail(
            &project,
            &versions,
            &HashMap::new(),
            &HashMap::new(),
            Some("1.21.4"),
            Some("forge"),
            ShaderLoaderStatus::default(),
        );
        assert!(detail_forge.recommended_version_id.is_none());
        assert_eq!(detail_forge.versions[0].loader_match, MatchLevel::Mismatch);
    }

    #[test]
    fn shader_smart_recommend_prefers_iris_when_iris_is_installed() {
        let project = serde_json::json!({
            "id": "s1", "slug": "bsl", "project_type": "shader", "title": "BSL Shaders"
        });
        let versions = vec![
            serde_json::json!({
                "id": "v-of",
                "version_number": "8.2-of",
                "version_type": "release",
                "date_published": "2025-03-01T00:00:00Z",
                "game_versions": ["1.21.4"],
                "loaders": ["optifine"],
                "files": [{"filename": "bsl-of.zip", "size": 4096, "primary": true}],
                "dependencies": []
            }),
            serde_json::json!({
                "id": "v-iris",
                "version_number": "8.2-iris",
                "version_type": "release",
                "date_published": "2025-02-20T00:00:00Z",
                "game_versions": ["1.21.4"],
                "loaders": ["iris"],
                "files": [{"filename": "bsl-iris.zip", "size": 4096, "primary": true}],
                "dependencies": []
            }),
        ];
        let detail = build_project_detail(
            &project,
            &versions,
            &HashMap::new(),
            &HashMap::new(),
            Some("1.21.4"),
            Some("fabric"),
            ShaderLoaderStatus {
                iris: true,
                optifine: false,
            },
        );
        assert_eq!(detail.recommended_version_id.as_deref(), Some("v-iris"));
    }
}
