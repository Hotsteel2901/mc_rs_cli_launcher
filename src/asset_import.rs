//! Universal Minecraft asset classifier, terminal drag-and-drop path parser,
//! and unified asset importer.
//!
//! Works purely in a CLI-ONLY terminal:
//! - Dragging one or more files/folders from a desktop file manager onto any
//!   terminal emulator pastes paths via bracketed paste (`Event::Paste`) or onto
//!   a shell command line (`hot-rs-launcher import <paths...>`).
//! - This module unquotes/unescapes `file://` URIs, POSIX shell quotes, Windows
//!   quotes, backslash escapes and `~/` prefixes, classifies each Minecraft
//!   asset automatically, and dispatches it to the matching safe importer.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::content::ContentManager;
use crate::error::{AppError, AppResult};
use crate::fabric::FabricManager;
use crate::forge::ForgeManager;
use crate::instance::{InstanceManager, ModpackImport};
use crate::modpack::{self, ModpackImportOptions, ModpackSummary};
use crate::neoforge::NeoForgeManager;
use crate::quilt::QuiltManager;
use crate::util;

/// Detected Minecraft asset type for a dropped or user-supplied file/folder.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssetKind {
    Modpack(ModpackSummary),
    Mod {
        mod_id: Option<String>,
        display_name: Option<String>,
        loaders: Vec<String>,
    },
    Save {
        world_name: Option<String>,
    },
    ResourcePack {
        description: String,
        pack_format: Option<u32>,
    },
    ShaderPack,
    DataPack {
        description: String,
    },
    Backup {
        instance_id: Option<String>,
        base: Option<String>,
        with_mods: bool,
    },
    Unknown {
        reason: String,
    },
}

impl AssetKind {
    pub fn badge(&self) -> &'static str {
        match self {
            Self::Modpack(summary) => summary.format.badge(),
            Self::Mod { .. } => "MOD",
            Self::Save { .. } => "WORLD SAVE",
            Self::ResourcePack { .. } => "RESOURCE PACK",
            Self::ShaderPack => "SHADER",
            Self::DataPack { .. } => "DATA PACK",
            Self::Backup { .. } => "BACKUP",
            Self::Unknown { .. } => "UNKNOWN",
        }
    }

    pub fn label(&self, chinese: bool) -> String {
        match self {
            Self::Modpack(summary) => summary.format.label(chinese).to_string(),
            Self::Mod { .. } => if chinese {
                "模组 (.jar)"
            } else {
                "Mod (.jar)"
            }
            .into(),
            Self::Save { .. } => if chinese {
                "世界存档"
            } else {
                "World Save"
            }
            .into(),
            Self::ResourcePack { .. } => if chinese {
                "资源包"
            } else {
                "Resource Pack"
            }
            .into(),
            Self::ShaderPack => if chinese { "光影包" } else { "Shader Pack" }.into(),
            Self::DataPack { .. } => if chinese { "数据包" } else { "Data Pack" }.into(),
            Self::Backup { .. } => if chinese {
                "实例备份"
            } else {
                "Instance Backup"
            }
            .into(),
            Self::Unknown { .. } => if chinese {
                "未识别文件"
            } else {
                "Unrecognized"
            }
            .into(),
        }
    }

    pub fn needs_instance(&self) -> bool {
        matches!(
            self,
            Self::Mod { .. }
                | Self::Save { .. }
                | Self::ResourcePack { .. }
                | Self::ShaderPack
                | Self::DataPack { .. }
        )
    }

    pub fn is_supported(&self) -> bool {
        !matches!(self, Self::Unknown { .. })
    }

    pub fn is_modpack(&self) -> bool {
        matches!(self, Self::Modpack(_))
    }

    pub fn supports_enable(&self) -> bool {
        matches!(self, Self::ResourcePack { .. } | Self::ShaderPack)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct DetectedAsset {
    pub path: PathBuf,
    pub display_name: String,
    pub size_bytes: u64,
    pub kind: AssetKind,
}

impl DetectedAsset {
    pub fn detail_line(&self, chinese: bool) -> String {
        match &self.kind {
            AssetKind::Modpack(s) => {
                let mut parts = vec![format!("MC {}", s.mc_version)];
                if let Some(loader) = s.loader.as_deref() {
                    if let Some(ver) = s.loader_version.as_deref() {
                        parts.push(format!("{loader} {ver}"));
                    } else {
                        parts.push(loader.to_string());
                    }
                }
                if s.remote_files > 0 {
                    parts.push(if chinese {
                        format!("{} 个远程文件", s.remote_files)
                    } else {
                        format!("{} remote file(s)", s.remote_files)
                    });
                }
                if s.override_entries > 0 {
                    parts.push(if chinese {
                        format!("{} 个覆写文件", s.override_entries)
                    } else {
                        format!("{} override(s)", s.override_entries)
                    });
                }
                if let Some(ram) = s.recommended_ram_mb {
                    parts.push(format!("RAM {ram} MiB"));
                }
                parts.join(" · ")
            }
            AssetKind::Mod {
                mod_id,
                display_name,
                loaders,
            } => {
                let mut parts = Vec::new();
                if let Some(name) = display_name.as_deref().or(mod_id.as_deref()) {
                    parts.push(name.to_string());
                }
                if !loaders.is_empty() {
                    parts.push(loaders.join("/"));
                }
                if parts.is_empty() {
                    if chinese {
                        "将复制到当前实例 mods/".into()
                    } else {
                        "Will copy into instance mods/".into()
                    }
                } else {
                    parts.join(" · ")
                }
            }
            AssetKind::Save { world_name } => match world_name {
                Some(name) if chinese => format!("世界：{name}"),
                Some(name) => format!("World: {name}"),
                None if chinese => "将解压到当前实例 saves/".into(),
                None => "Will extract into instance saves/".into(),
            },
            AssetKind::ResourcePack {
                description,
                pack_format,
            } => {
                let mut parts = Vec::new();
                if let Some(fmt) = pack_format {
                    parts.push(format!("format {fmt}"));
                }
                if !description.is_empty() {
                    parts.push(description.clone());
                }
                if parts.is_empty() {
                    if chinese {
                        "将导入到 resourcepacks/".into()
                    } else {
                        "Will import into resourcepacks/".into()
                    }
                } else {
                    parts.join(" · ")
                }
            }
            AssetKind::ShaderPack => if chinese {
                "将导入到 shaderpacks/"
            } else {
                "Will import into shaderpacks/"
            }
            .into(),
            AssetKind::DataPack { description } => {
                if description.is_empty() {
                    if chinese {
                        "将导入到数据包目录"
                    } else {
                        "Will import into datapacks dir"
                    }
                    .into()
                } else {
                    description.clone()
                }
            }
            AssetKind::Backup {
                instance_id,
                base,
                with_mods,
            } => {
                let mut parts = Vec::new();
                if let Some(id) = instance_id {
                    parts.push(if chinese {
                        format!("实例 {id}")
                    } else {
                        format!("instance {id}")
                    });
                }
                if let Some(b) = base {
                    parts.push(format!("MC {b}"));
                }
                if *with_mods {
                    parts.push(if chinese { "含模组" } else { "with mods" }.into());
                }
                parts.join(" · ")
            }
            AssetKind::Unknown { reason } => reason.clone(),
        }
    }
}

/// Options controlling how a detected asset is imported.
#[derive(Clone, Debug)]
pub struct AssetImportOptions {
    pub instance: Option<String>,
    pub name: Option<String>,
    pub install_loader: bool,
    pub enable: bool,
    pub java: Option<String>,
    pub cf_api_key: Option<String>,
    pub manual_dir: Option<PathBuf>,
    pub threads: usize,
}

impl Default for AssetImportOptions {
    fn default() -> Self {
        Self {
            instance: None,
            name: None,
            install_loader: false,
            enable: false,
            java: None,
            cf_api_key: None,
            manual_dir: None,
            threads: 16,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AssetImportOutcome {
    pub path: PathBuf,
    pub kind: String,
    pub target_instance: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loader_installed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loader_error: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing_files: Vec<modpack::MissingModpackFile>,
}

// ─── Terminal Drag-and-Drop Path Parser ────────────────────────────

/// Parse one or more file/folder paths pasted by a terminal emulator during
/// drag-and-drop (handles `file://` URIs, UTF-8 `%XX` encoding, POSIX single
/// quotes, double quotes, backslash-escaped spaces, newlines, and `~/`).
pub fn parse_dropped_paths(raw: &str) -> Vec<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    // Fast path: if the entire trimmed payload is literally an existing path
    // (for example, an unquoted path with spaces pasted directly).
    if !trimmed.contains('\n') && !trimmed.contains('\r') {
        if let Some(direct) = normalize_single_token(trimmed) {
            if direct.exists() {
                return vec![direct];
            }
        }
    }

    let mut raw_tokens: Vec<String> = Vec::new();
    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // If an entire line is a single file:// URI or existing path, keep it intact.
        if line.starts_with("file://") {
            if line.matches("file://").count() == 1 {
                if let Some(whole) = normalize_single_token(line) {
                    if whole.exists() {
                        raw_tokens.push(line.to_string());
                        continue;
                    }
                }
            }
            for part in line.split_whitespace() {
                raw_tokens.push(part.to_string());
            }
            continue;
        }
        if let Some(whole) = normalize_single_token(line) {
            if whole.exists() {
                raw_tokens.push(line.to_string());
                continue;
            }
        }
        tokenize_shell_paths(line, &mut raw_tokens);
    }

    let mut out = Vec::new();
    for token in raw_tokens {
        if let Some(path) = normalize_single_token(&token) {
            if !out.contains(&path) {
                out.push(path);
            }
        }
    }
    out
}

/// Unwrap a single drag-and-dropped path string for text inputs (e.g., stripping
/// surrounding `'...'` / `"..."`, decoding `file://` URIs, and unescaping `\ `).
pub fn unwrap_single_dropped_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let looks_like_drop = trimmed.starts_with("file://")
        || (trimmed.starts_with('\'') && trimmed.ends_with('\''))
        || (trimmed.starts_with('"') && trimmed.ends_with('"'))
        || trimmed.contains("\\ ");
    let parsed = parse_dropped_paths(trimmed);
    if parsed.len() == 1 && (looks_like_drop || parsed[0].exists()) {
        return Some(parsed[0].to_string_lossy().to_string());
    }
    None
}

fn tokenize_shell_paths(line: &str, out: &mut Vec<String>) {
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_token = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    current.push(ch);
                    has_token = true;
                }
            }
            Some('"') => {
                if ch == '"' {
                    quote = None;
                } else if ch == '\\' && !cfg!(windows) {
                    if let Some(&next) = chars.peek() {
                        if matches!(next, '"' | '\\' | '$' | '`') {
                            current.push(chars.next().unwrap());
                            has_token = true;
                            continue;
                        }
                    }
                    current.push(ch);
                    has_token = true;
                } else {
                    current.push(ch);
                    has_token = true;
                }
            }
            Some(_) => unreachable!(),
            None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    has_token = true;
                }
                '\\' if !is_windows_drive_prefix(&current) || chars.peek() == Some(&' ') => {
                    if let Some(&next) = chars.peek() {
                        if matches!(
                            next,
                            ' ' | '\t'
                                | '\''
                                | '"'
                                | '\\'
                                | '('
                                | ')'
                                | '['
                                | ']'
                                | '&'
                                | ';'
                                | '$'
                                | '!'
                                | '#'
                                | '*'
                                | '?'
                                | '~'
                        ) {
                            current.push(chars.next().unwrap());
                            has_token = true;
                            continue;
                        }
                    }
                    current.push(ch);
                    has_token = true;
                }
                c if c.is_whitespace() => {
                    if has_token {
                        out.push(std::mem::take(&mut current));
                        has_token = false;
                    }
                }
                _ => {
                    current.push(ch);
                    has_token = true;
                }
            },
        }
    }
    if has_token {
        out.push(current);
    }
}

fn is_windows_drive_prefix(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn normalize_single_token(token: &str) -> Option<PathBuf> {
    let mut s = token.trim().to_string();
    if s.is_empty() {
        return None;
    }
    if (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
        || (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
    {
        s = s[1..s.len() - 1].to_string();
    }
    if s.starts_with("file://") {
        if let Ok(parsed) = url::Url::parse(&s) {
            if let Ok(p) = parsed.to_file_path() {
                return Some(p);
            }
            // Fallback manual percent-decoding for cross-platform tests (e.g. file:///C:/... on Linux)
            let decoded = percent_decode_utf8(parsed.path());
            if !decoded.is_empty() {
                return Some(PathBuf::from(decoded));
            }
        }
        let stripped = s
            .strip_prefix("file://localhost")
            .or_else(|| s.strip_prefix("file://"))
            .unwrap_or(&s);
        let decoded = percent_decode_utf8(stripped);
        if !decoded.is_empty() {
            return Some(PathBuf::from(decoded));
        }
    }
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return Some(home.join(rest));
        }
    }
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = hex_val(bytes[i + 1]);
            let lo = hex_val(bytes[i + 2]);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ─── Asset Classification ──────────────────────────────────────────

/// Inspect a local file or folder and classify what Minecraft asset it is.
pub fn inspect_asset(path: &Path) -> DetectedAsset {
    let display_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    let size_bytes = if path.is_file() {
        path.metadata().map(|m| m.len()).unwrap_or(0)
    } else {
        0
    };

    if !path.exists() {
        return DetectedAsset {
            path: path.to_path_buf(),
            display_name,
            size_bytes: 0,
            kind: AssetKind::Unknown {
                reason: "Path does not exist".into(),
            },
        };
    }

    if path.is_dir() {
        let kind = classify_directory(path);
        return DetectedAsset {
            path: path.to_path_buf(),
            display_name,
            size_bytes,
            kind,
        };
    }

    let lower = display_name.to_ascii_lowercase();
    let kind = if lower.ends_with(".jar") || lower.ends_with(".jar.disabled") {
        classify_jar(path)
    } else if lower.ends_with(".mrpack") || lower.ends_with(".zip") {
        classify_zip(path)
    } else {
        AssetKind::Unknown {
            reason: "Unsupported file type (expected .zip, .mrpack, .jar, or folder)".into(),
        }
    };

    DetectedAsset {
        path: path.to_path_buf(),
        display_name,
        size_bytes,
        kind,
    }
}

fn classify_directory(dir: &Path) -> AssetKind {
    if dir.join("level.dat").is_file() {
        let world_name = dir.file_name().map(|n| n.to_string_lossy().to_string());
        return AssetKind::Save { world_name };
    }
    if dir.join("shaders").is_dir() {
        return AssetKind::ShaderPack;
    }
    let mcmeta = dir.join("pack.mcmeta");
    if mcmeta.is_file() {
        let (description, pack_format) = fs::read_to_string(&mcmeta)
            .ok()
            .map(|t| parse_pack_mcmeta(&t))
            .unwrap_or_default();
        if dir.join("data").is_dir() && !dir.join("assets").is_dir() {
            return AssetKind::DataPack { description };
        }
        return AssetKind::ResourcePack {
            description,
            pack_format,
        };
    }
    AssetKind::Unknown {
        reason: "Folder does not contain level.dat, shaders/, or pack.mcmeta".into(),
    }
}

fn classify_jar(path: &Path) -> AssetKind {
    let Ok(file) = fs::File::open(path) else {
        return AssetKind::Unknown {
            reason: "Cannot open JAR file".into(),
        };
    };
    let Ok(mut zip) = zip::ZipArchive::new(file) else {
        return AssetKind::Unknown {
            reason: "Not a valid ZIP/JAR archive".into(),
        };
    };
    let (mod_id, display_name, loaders) = inspect_mod_jar(&mut zip);
    AssetKind::Mod {
        mod_id,
        display_name,
        loaders,
    }
}

fn classify_zip(path: &Path) -> AssetKind {
    // 1. Modpack formats (.mrpack, CurseForge, MCBBS, MultiMC/Prism, HMCL, Bundled ZIP)
    if let Ok(summary) = modpack::inspect_modpack(path) {
        return AssetKind::Modpack(summary);
    }

    let Ok(file) = fs::File::open(path) else {
        return AssetKind::Unknown {
            reason: "Cannot open archive".into(),
        };
    };
    let Ok(mut zip) = zip::ZipArchive::new(file) else {
        return AssetKind::Unknown {
            reason: "Archive is not a valid ZIP file".into(),
        };
    };

    let mut names = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            names.push(entry.name().replace('\\', "/"));
        }
    }

    // 2. World Save (level.dat at root or inside single folder)
    if let Some(level_entry) = names.iter().find(|n| {
        let trimmed = n.trim_start_matches("./");
        !trimmed.starts_with("__MACOSX/")
            && (trimmed == "level.dat"
                || (trimmed.ends_with("/level.dat") && trimmed.matches('/').count() == 1))
    }) {
        let world_name = level_entry
            .strip_suffix("/level.dat")
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| path.file_stem().map(|s| s.to_string_lossy().to_string()));
        return AssetKind::Save { world_name };
    }

    // 3. Hot-RS-Launcher instance backup (backup.json)
    if let Some(backup_entry) = names.iter().find(|n| n.eq_ignore_ascii_case("backup.json")) {
        if let Ok(mut entry) = zip.by_name(backup_entry) {
            let mut text = String::new();
            if entry.size() <= 1024 * 1024 && entry.read_to_string(&mut text).is_ok() {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                    return AssetKind::Backup {
                        instance_id: json["id"].as_str().map(String::from),
                        base: json["base"].as_str().map(String::from),
                        with_mods: json["with_mods"].as_bool().unwrap_or(false),
                    };
                }
            }
        }
    }

    // 4. Shader Pack (shaders/ directory with GLSL/properties files)
    let has_shaders = names.iter().any(|n| {
        let lower = n.to_ascii_lowercase();
        !lower.starts_with("__macosx/")
            && (lower.starts_with("shaders/") || lower.contains("/shaders/"))
            && (lower.ends_with(".vsh")
                || lower.ends_with(".fsh")
                || lower.ends_with(".glsl")
                || lower.ends_with(".csh")
                || lower.ends_with("shaders.properties"))
    });
    if has_shaders {
        return AssetKind::ShaderPack;
    }

    // 5. Resource Pack vs Data Pack (pack.mcmeta at root)
    if let Some(mcmeta_entry) = names.iter().find(|n| n.eq_ignore_ascii_case("pack.mcmeta")) {
        let (description, pack_format) = zip
            .by_name(mcmeta_entry)
            .ok()
            .and_then(|mut entry| {
                if entry.size() > 1024 * 1024 {
                    return None;
                }
                let mut text = String::new();
                entry.read_to_string(&mut text).ok()?;
                Some(parse_pack_mcmeta(&text))
            })
            .unwrap_or_default();
        let has_data = names.iter().any(|n| n.starts_with("data/"));
        let has_assets = names.iter().any(|n| n.starts_with("assets/"));
        if has_data && !has_assets {
            return AssetKind::DataPack { description };
        }
        return AssetKind::ResourcePack {
            description,
            pack_format,
        };
    }

    // 6. Mod archive packaged with .zip extension
    let (mod_id, display_name, loaders) = inspect_mod_jar(&mut zip);
    if !loaders.is_empty() || mod_id.is_some() {
        return AssetKind::Mod {
            mod_id,
            display_name,
            loaders,
        };
    }

    AssetKind::Unknown {
        reason: "ZIP archive is not a recognized modpack, world, resource pack, shader, or backup"
            .into(),
    }
}

fn inspect_mod_jar(
    zip: &mut zip::ZipArchive<fs::File>,
) -> (Option<String>, Option<String>, Vec<String>) {
    let mut mod_id = None;
    let mut display_name = None;
    let mut loaders = Vec::new();

    if let Ok(mut entry) = zip.by_name("fabric.mod.json") {
        loaders.push("fabric".into());
        if entry.size() <= 1024 * 1024 {
            let mut text = String::new();
            if entry.read_to_string(&mut text).is_ok() {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    mod_id = v["id"].as_str().map(String::from);
                    display_name = v["name"].as_str().map(String::from);
                }
            }
        }
    }
    if let Ok(mut entry) = zip.by_name("quilt.mod.json") {
        if !loaders.iter().any(|l| l == "quilt") {
            loaders.push("quilt".into());
        }
        if mod_id.is_none() && entry.size() <= 1024 * 1024 {
            let mut text = String::new();
            if entry.read_to_string(&mut text).is_ok() {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    mod_id = v["quilt_loader"]["id"].as_str().map(String::from);
                    display_name = v["quilt_loader"]["metadata"]["name"]
                        .as_str()
                        .map(String::from);
                }
            }
        }
    }
    for (file_name, loader_name) in [
        ("META-INF/neoforge.mods.toml", "neoforge"),
        ("META-INF/mods.toml", "forge"),
    ] {
        if let Ok(mut entry) = zip.by_name(file_name) {
            if !loaders.iter().any(|l| l == loader_name) {
                loaders.push(loader_name.into());
            }
            if mod_id.is_none() && entry.size() <= 1024 * 1024 {
                let mut text = String::new();
                if entry.read_to_string(&mut text).is_ok() {
                    for line in text.lines() {
                        let line = line.trim();
                        if mod_id.is_none() {
                            if let Some(rest) = line.strip_prefix("modId") {
                                if let Some((_, v)) = rest.split_once('=') {
                                    let clean = v.trim().trim_matches('"').trim_matches('\'');
                                    if !clean.is_empty() {
                                        mod_id = Some(clean.to_string());
                                    }
                                }
                            }
                        }
                        if display_name.is_none() {
                            if let Some(rest) = line.strip_prefix("displayName") {
                                if let Some((_, v)) = rest.split_once('=') {
                                    let clean = v.trim().trim_matches('"').trim_matches('\'');
                                    if !clean.is_empty() {
                                        display_name = Some(clean.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if loaders.is_empty() && zip.by_name("mcmod.info").is_ok() {
        loaders.push("forge".into());
    }
    (mod_id, display_name, loaders)
}

fn parse_pack_mcmeta(text: &str) -> (String, Option<u32>) {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
    else {
        return (String::new(), None);
    };
    let pack = &parsed["pack"];
    let pack_format = pack["pack_format"].as_u64().map(|v| v as u32);
    let desc = match &pack["description"] {
        serde_json::Value::String(s) => s.trim().to_string(),
        serde_json::Value::Object(map) => map
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        _ => String::new(),
    };
    (desc, pack_format)
}

// ─── Unified Asset Execution ───────────────────────────────────────

/// Copy a local mod `.jar` safely into `<game_dir>/versions/<instance>/mods/`.
pub fn import_local_mod(game_dir: &Path, instance: &str, source: &Path) -> AppResult<String> {
    util::validate_component(instance)?;
    if !source.is_file() {
        return Err(AppError::Generic(format!(
            "Mod file does not exist: {}",
            source.display()
        )));
    }
    if !util::is_jar_intact(source) {
        return Err(AppError::Generic(format!(
            "Mod archive is corrupt or unreadable: {}",
            source.display()
        )));
    }
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| AppError::Generic("Invalid mod filename".into()))?;
    util::validate_component(&name)?;

    let mods_dir = game_dir.join("versions").join(instance).join("mods");
    fs::create_dir_all(&mods_dir)?;
    let target = mods_dir.join(&name);
    if target.exists() {
        let src_hash = util::sha1_file(source)?;
        let dst_hash = util::sha1_file(&target)?;
        if src_hash.eq_ignore_ascii_case(&dst_hash) {
            return Ok(name);
        }
        return Err(AppError::Generic(format!(
            "Mod '{name}' already exists in '{instance}' with different contents"
        )));
    }
    let mut temp = tempfile::NamedTempFile::new_in(&mods_dir)?;
    let mut reader = fs::File::open(source)?;
    std::io::copy(&mut reader, &mut temp)?;
    temp.persist(&target).map_err(|error| {
        AppError::Generic(format!(
            "Cannot write {}: {}",
            target.display(),
            error.error
        ))
    })?;
    Ok(name)
}

/// Copy a local data pack `.zip` or folder into the instance's global datapack
/// directory (`config/paxi/datapacks`, `config/openloader/data`, or `datapacks`).
pub fn import_local_datapack(
    game_dir: &Path,
    instance: &str,
    source: &Path,
) -> AppResult<(String, PathBuf)> {
    util::validate_component(instance)?;
    let inst_dir = game_dir.join("versions").join(instance);
    let dest_dir = if inst_dir.join("config/paxi").is_dir() {
        inst_dir.join("config/paxi/datapacks")
    } else if inst_dir.join("config/openloader/data").is_dir() {
        inst_dir.join("config/openloader/data")
    } else {
        inst_dir.join("datapacks")
    };
    fs::create_dir_all(&dest_dir)?;
    let name = source
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| AppError::Generic("Invalid data pack filename".into()))?;
    util::validate_component(&name)?;
    let target = dest_dir.join(&name);
    if target.exists() {
        return Err(AppError::Generic(format!(
            "Data pack '{name}' already exists in {}",
            dest_dir.display()
        )));
    }
    if source.is_dir() {
        copy_dir_recursive(source, &target)?;
    } else {
        let mut temp = tempfile::NamedTempFile::new_in(&dest_dir)?;
        let mut reader = fs::File::open(source)?;
        std::io::copy(&mut reader, &mut temp)?;
        temp.persist(&target).map_err(|error| {
            AppError::Generic(format!(
                "Cannot write {}: {}",
                target.display(),
                error.error
            ))
        })?;
    }
    Ok((name, dest_dir))
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> AppResult<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            continue;
        }
        let target = dst.join(entry.file_name());
        if kind.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Install the loader declared by an imported modpack.
pub fn install_modpack_loader(
    game_dir: &Path,
    report: &ModpackImport,
    java: Option<&str>,
) -> Option<Result<String, String>> {
    let loader = report.loader.as_deref()?;
    if crate::instance::loader_profile_path(game_dir, loader, &report.id).is_some() {
        return Some(Ok(format!("{loader} already installed")));
    }
    let result = match loader {
        "fabric" => FabricManager::new(game_dir)
            .install(&report.base, report.loader_version.as_deref())
            .map(|(jars, _)| format!("fabric ({} libraries)", jars.len())),
        "quilt" => QuiltManager::new(game_dir)
            .install(&report.base, report.loader_version.as_deref())
            .map(|(jars, _)| format!("quilt ({} libraries)", jars.len())),
        "forge" => ForgeManager::new(game_dir)
            .install(&report.base, report.loader_version.as_deref(), java)
            .map(|(id, _)| format!("forge ({id})")),
        "neoforge" => NeoForgeManager::new(game_dir)
            .install(&report.base, report.loader_version.as_deref(), java)
            .map(|(id, _)| format!("neoforge ({id})")),
        other => Err(AppError::Loader(format!("Unsupported loader {other}"))),
    };
    Some(result.map_err(|e| e.to_string()))
}

/// Import a single detected asset using the unified rules shared by CLI and TUI.
pub fn import_detected_asset(
    game_dir: &Path,
    asset: &DetectedAsset,
    options: &AssetImportOptions,
) -> AppResult<AssetImportOutcome> {
    let resolve_instance = || -> AppResult<String> {
        if let Some(id) = options.instance.as_deref().filter(|s| !s.is_empty()) {
            return Ok(id.to_string());
        }
        let installed = crate::mod_manager::ModManager::list_installed_versions(game_dir);
        if installed.len() == 1 {
            return Ok(installed[0].clone());
        }
        Err(AppError::Generic(if installed.is_empty() {
            "No installed Minecraft instance found; download a version or import a modpack first."
                .into()
        } else {
            format!(
                "Multiple instances installed ({}); specify target with -v <instance>",
                installed.join(", ")
            )
        }))
    };

    match &asset.kind {
        AssetKind::Modpack(_) => {
            let report = modpack::import_modpack(
                game_dir,
                &asset.path,
                &ModpackImportOptions {
                    name: options.name.clone(),
                    cf_api_key: options.cf_api_key.clone(),
                    manual_dir: options.manual_dir.clone(),
                    threads: options.threads.max(1),
                },
            )?;
            let mut loader_installed = None;
            let mut loader_error = None;
            if options.install_loader {
                if let Some(res) =
                    install_modpack_loader(game_dir, &report, options.java.as_deref())
                {
                    match res {
                        Ok(msg) => loader_installed = Some(msg),
                        Err(err) => loader_error = Some(err),
                    }
                }
            }
            let summary = format!(
                "Imported {} modpack '{}' (MC {}{}, {} files, {} overrides{})",
                report.format,
                report.id,
                report.base,
                report
                    .loader
                    .as_deref()
                    .map(|l| format!(" + {l}"))
                    .unwrap_or_default(),
                report.files,
                report.overrides,
                if report.missing_files.is_empty() {
                    String::new()
                } else {
                    format!(", {} missing", report.missing_files.len())
                }
            );
            Ok(AssetImportOutcome {
                path: asset.path.clone(),
                kind: format!("modpack:{}", report.format),
                target_instance: report.id,
                summary,
                loader_installed,
                loader_error,
                missing_files: report.missing_files,
            })
        }
        AssetKind::Mod { .. } => {
            let instance = resolve_instance()?;
            let name = import_local_mod(game_dir, &instance, &asset.path)?;
            Ok(AssetImportOutcome {
                path: asset.path.clone(),
                kind: "mod".into(),
                target_instance: instance.clone(),
                summary: format!("Imported mod '{name}' into {instance}/mods"),
                loader_installed: None,
                loader_error: None,
                missing_files: Vec::new(),
            })
        }
        AssetKind::Save { .. } => {
            let instance = resolve_instance()?;
            let folder = ContentManager::new(game_dir).import_save(
                &instance,
                &asset.path,
                options.name.as_deref(),
            )?;
            Ok(AssetImportOutcome {
                path: asset.path.clone(),
                kind: "save".into(),
                target_instance: instance.clone(),
                summary: format!("Imported world '{folder}' into {instance}/saves"),
                loader_installed: None,
                loader_error: None,
                missing_files: Vec::new(),
            })
        }
        AssetKind::ResourcePack { .. } => {
            let instance = resolve_instance()?;
            let cm = ContentManager::new(game_dir);
            let name = cm.import_resourcepack(&instance, &asset.path)?;
            if options.enable {
                let _ = cm.set_resourcepack_enabled(&instance, &name, true);
            }
            Ok(AssetImportOutcome {
                path: asset.path.clone(),
                kind: "resourcepack".into(),
                target_instance: instance.clone(),
                summary: format!(
                    "Imported resource pack '{name}' into {instance}/resourcepacks{}",
                    if options.enable { " (enabled)" } else { "" }
                ),
                loader_installed: None,
                loader_error: None,
                missing_files: Vec::new(),
            })
        }
        AssetKind::ShaderPack => {
            let instance = resolve_instance()?;
            let cm = ContentManager::new(game_dir);
            let name = cm.import_shader(&instance, &asset.path)?;
            if options.enable {
                let _ = cm.set_shader_enabled(&instance, &name, true);
            }
            Ok(AssetImportOutcome {
                path: asset.path.clone(),
                kind: "shader".into(),
                target_instance: instance.clone(),
                summary: format!(
                    "Imported shader pack '{name}' into {instance}/shaderpacks{}",
                    if options.enable { " (enabled)" } else { "" }
                ),
                loader_installed: None,
                loader_error: None,
                missing_files: Vec::new(),
            })
        }
        AssetKind::DataPack { .. } => {
            let instance = resolve_instance()?;
            let (name, dir) = import_local_datapack(game_dir, &instance, &asset.path)?;
            Ok(AssetImportOutcome {
                path: asset.path.clone(),
                kind: "datapack".into(),
                target_instance: instance,
                summary: format!("Imported data pack '{name}' into {}", dir.display()),
                loader_installed: None,
                loader_error: None,
                missing_files: Vec::new(),
            })
        }
        AssetKind::Backup { .. } => {
            let (id, count) =
                InstanceManager::new(game_dir).restore(&asset.path, options.instance.as_deref())?;
            Ok(AssetImportOutcome {
                path: asset.path.clone(),
                kind: "backup".into(),
                target_instance: id.clone(),
                summary: format!("Restored backup into '{id}' ({count} files)"),
                loader_installed: None,
                loader_error: None,
                missing_files: Vec::new(),
            })
        }
        AssetKind::Unknown { reason } => Err(AppError::Generic(format!(
            "Cannot import '{}': {reason}",
            asset.path.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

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

    #[test]
    fn parse_dropped_paths_handles_quotes_escapes_file_uris_and_multi_drop() {
        let single = parse_dropped_paths("'/home/hhg/下载/BMC4-FORGE-1.20.1-v63-HF.zip' ");
        assert_eq!(
            single,
            vec![PathBuf::from("/home/hhg/下载/BMC4-FORGE-1.20.1-v63-HF.zip")]
        );

        let uri = parse_dropped_paths(
            "file:///home/hhg/%E4%B8%8B%E8%BD%BD/BMC4-FORGE-1.20.1-v63-HF.zip\r\n",
        );
        assert_eq!(
            uri,
            vec![PathBuf::from("/home/hhg/下载/BMC4-FORGE-1.20.1-v63-HF.zip")]
        );

        let mixed = parse_dropped_paths(r"C:\Games\My\ Pack\a.jar D:\Mods\b.zip");
        assert_eq!(
            mixed,
            vec![
                PathBuf::from(r"C:\Games\My Pack\a.jar"),
                PathBuf::from(r"D:\Mods\b.zip")
            ]
        );
        let escaped = parse_dropped_paths(r"/tmp/My\ Pack\ \(v1\).zip /tmp/sodium.jar");
        assert_eq!(
            escaped,
            vec![
                PathBuf::from("/tmp/My Pack (v1).zip"),
                PathBuf::from("/tmp/sodium.jar"),
            ]
        );

        let double_quoted = parse_dropped_paths("\"/tmp/a b.jar\" \"/tmp/c d.zip\"");
        assert_eq!(
            double_quoted,
            vec![PathBuf::from("/tmp/a b.jar"), PathBuf::from("/tmp/c d.zip")]
        );

        let unwrapped = unwrap_single_dropped_path(
            "file:///home/hhg/%E4%B8%8B%E8%BD%BD/BMC4-FORGE-1.20.1-v63-HF.zip",
        );
        assert_eq!(
            unwrapped.as_deref(),
            Some("/home/hhg/下载/BMC4-FORGE-1.20.1-v63-HF.zip")
        );
    }

    #[test]
    fn inspect_and_import_classifies_all_minecraft_asset_types() {
        let dir = tempfile::tempdir().unwrap();
        let game_dir = dir.path().join("mc");
        let vdir = game_dir.join("versions/1.20.1");
        fs::create_dir_all(&vdir).unwrap();
        fs::write(
            vdir.join("1.20.1.json"),
            r#"{"id":"1.20.1","mainClass":"net.minecraft.client.main.Main","libraries":[]}"#,
        )
        .unwrap();

        // 1. Mod JAR (Forge)
        let mod_jar = dir.path().join("cool-forge.jar");
        make_zip(
            &mod_jar,
            &[(
                "META-INF/mods.toml",
                b"modLoader=\"javafml\"\n[[mods]]\nmodId=\"coolmod\"\ndisplayName=\"Cool Mod\"\n",
            )],
        );
        let det_mod = inspect_asset(&mod_jar);
        assert!(matches!(
            &det_mod.kind,
            AssetKind::Mod { mod_id: Some(id), loaders, .. } if id == "coolmod" && loaders == &["forge"]
        ));

        // 2. Resource pack ZIP
        let rp = dir.path().join("stay-true.zip");
        make_zip(
            &rp,
            &[
                (
                    "pack.mcmeta",
                    br#"{"pack":{"pack_format":15,"description":"Pretty textures"}}"#,
                ),
                ("assets/minecraft/textures/a.png", b"png"),
            ],
        );
        let det_rp = inspect_asset(&rp);
        assert!(matches!(
            &det_rp.kind,
            AssetKind::ResourcePack {
                pack_format: Some(15),
                ..
            }
        ));

        // 3. Data pack ZIP
        let dp = dir.path().join("compat-dp.zip");
        make_zip(
            &dp,
            &[
                (
                    "pack.mcmeta",
                    br#"{"pack":{"pack_format":15,"description":"Compat recipes"}}"#,
                ),
                ("data/compat/recipes/a.json", b"{}"),
            ],
        );
        let det_dp = inspect_asset(&dp);
        assert!(matches!(&det_dp.kind, AssetKind::DataPack { .. }));

        // 4. Shader pack ZIP
        let sp = dir.path().join("bsl.zip");
        make_zip(
            &sp,
            &[
                ("shaders/gbuffers_terrain.fsh", b"void main(){}"),
                ("shaders/shaders.properties", b"shadow.enabled=true"),
            ],
        );
        let det_sp = inspect_asset(&sp);
        assert!(matches!(&det_sp.kind, AssetKind::ShaderPack));

        // 5. World save ZIP
        let save = dir.path().join("my-world.zip");
        make_zip(&save, &[("MyWorld/level.dat", b"nbt")]);
        let det_save = inspect_asset(&save);
        assert!(matches!(
            &det_save.kind,
            AssetKind::Save { world_name: Some(w) } if w == "MyWorld"
        ));

        // Import all 5 via unified importer!
        let opts = AssetImportOptions {
            instance: Some("1.20.1".into()),
            enable: true,
            ..Default::default()
        };
        for asset in [&det_mod, &det_rp, &det_dp, &det_sp, &det_save] {
            let outcome = import_detected_asset(&game_dir, asset, &opts).unwrap();
            assert_eq!(outcome.target_instance, "1.20.1");
        }
        assert!(vdir.join("mods/cool-forge.jar").is_file());
        assert!(vdir.join("resourcepacks/stay-true.zip").is_file());
        assert!(vdir.join("datapacks/compat-dp.zip").is_file());
        assert!(vdir.join("shaderpacks/bsl.zip").is_file());
        // World folders are named after the archive stem by ContentManager::import_save.
        assert!(vdir.join("saves/my-world/level.dat").is_file());
    }
}
