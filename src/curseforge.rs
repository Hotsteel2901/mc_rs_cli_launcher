//! CurseForge Core API. Metadata requests and public artifact downloads never share headers.
use crate::{error::AppResult, http, instance, modpack, util, yggdrasil::prompt};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;
use zeroize::Zeroizing;

const API: &str = "https://api.curseforge.com";
const ENV: &str = "MC_LAUNCHER_CF_API_BASE";
fn fixture(origin: &str) -> bool {
    Url::parse(origin).is_ok_and(|u| {
        u.scheme() == "http"
            && u.host_str() == Some("127.0.0.1")
            && u.port().is_some()
            && origin == u.origin().ascii_serialization()
    }) && std::env::var("HOT_RS_FIXTURE_ORIGIN").is_ok_and(|s| s == origin)
}
pub(crate) fn trusted_download(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw) else {
        return false;
    };
    if raw.chars().any(char::is_control)
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let origin = url.origin().ascii_serialization();
    let host = url.host_str().unwrap_or_default();
    (url.scheme() == "https"
        && url.port().is_none()
        && (host.ends_with(".forgecdn.net") || host.ends_with(".curseforge.com")))
        || (fixture(&origin) && std::env::var(ENV).is_ok_and(|s| s == origin))
}
fn identifier(value: &str) -> AppResult<u64> {
    value
        .parse::<u64>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| "Use a positive numeric CurseForge ID.".into())
}
fn class(kind: &str) -> AppResult<u64> {
    Ok(match kind {
        "mods" => 6,
        "resourcepacks" => 12,
        "modpacks" => 4471,
        "shaders" => 6552,
        _ => return Err("Choose mods, resourcepacks, shaders or modpacks".into()),
    })
}
fn loader(kind: &str) -> AppResult<u64> {
    Ok(match kind {
        "forge" => 1,
        "fabric" => 4,
        "quilt" => 5,
        "neoforge" => 6,
        _ => return Err("Choose forge, fabric, quilt or neoforge".into()),
    })
}
fn safe_text(input: &Value, max: usize) -> String {
    input
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(max)
        .collect()
}
fn manual(project: u64, file: u64) -> String {
    format!("https://www.curseforge.com/projects/{project}/files/{file}")
}
fn valid_sha(f: &Value) -> Option<String> {
    f["hashes"]
        .as_array()?
        .iter()
        .filter(|h| h["algo"] == 1)
        .filter_map(|h| h["value"].as_str())
        .find(|v| v.len() == 40 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
}
fn required(f: &Value) -> Vec<u64> {
    f["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["relationType"] == 3)
        .filter_map(|d| d["modId"].as_u64())
        .collect()
}
fn available(p: &Value, f: &Value) -> bool {
    p["allowModDistribution"] != false
        && f["isAvailable"] == true
        && f["downloadUrl"].as_str().is_some_and(trusted_download)
        && valid_sha(f).is_some()
        && f["fileLength"].as_u64().is_some_and(|n| n > 0)
}
fn summary(p: &Value) -> Value {
    json!({"project_id":p["id"],"name":safe_text(&p["name"],125),"class_id":p["classId"],"summary":safe_text(&p["summary"],512),
    "downloads":p["downloadCount"].as_u64(),"distribution_allowed":p["allowModDistribution"]!=false})
}
fn file_info(p: &Value, f: &Value) -> Value {
    let project = p["id"].as_u64().unwrap_or_default();
    let id = f["id"].as_u64().unwrap_or_default();
    let tags: Vec<_> = f["gameVersions"]
        .as_array()
        .into_iter()
        .flatten()
        .take(100)
        .map(|s| safe_text(s, 50))
        .collect();
    json!({"file_id":id,"name":safe_text(&f["fileName"],200),"bytes":f["fileLength"].as_u64(),"release_type":f["releaseType"].as_u64(),
          "tags":tags,"required_projects":required(f),"installable":available(p,f),"manual":manual(project,id)})
}
pub struct Catalogue {
    base: String,
    key: Zeroizing<String>,
}
pub struct Filter<'a> {
    pub version: Option<&'a str>,
    pub loader: Option<&'a str>,
    pub page: u32,
    pub limit: u32,
}
impl Filter<'_> {
    fn apply(&self, url: &mut Url) -> AppResult<()> {
        if self.page == 0
            || !(1..=50).contains(&self.limit)
            || self.page.saturating_mul(self.limit) > 10000
        {
            return Err("CurseForge supports pages of 1..50 results, first 10,000 only".into());
        }
        let mut q = url.query_pairs_mut();
        q.append_pair("index", &((self.page - 1) * self.limit).to_string())
            .append_pair("pageSize", &self.limit.to_string());
        if let Some(v) = self.version {
            q.append_pair("gameVersion", v);
        }
        if let Some(l) = self.loader {
            q.append_pair("modLoaderType", &loader(l)?.to_string());
        }
        Ok(())
    }
}
pub struct Install<'a> {
    pub game_dir: &'a Path,
    pub instance: Option<&'a str>,
    pub name: Option<String>,
    pub manual_dir: Option<PathBuf>,
    pub threads: usize,
    pub loader: Option<&'a str>,
}
impl Catalogue {
    pub fn new(explicit: Option<&str>) -> AppResult<Self> {
        let base = std::env::var(ENV).unwrap_or_else(|_| API.into());
        let key = if base == API {
            modpack::resolve_cf_api_key(explicit).ok_or("CurseForge needs MC_LAUNCHER_CF_API_KEY from the official developer console. Never send your key in chat.")?
        } else if fixture(&base) {
            "fixture-only".to_owned()
        } else {
            return Err("Refusing to send a CurseForge key to a custom API endpoint.".into());
        };
        if key.chars().any(|c| c.is_control() || c.is_whitespace()) || !key.is_ascii() {
            return Err("Invalid CurseForge API key format".into());
        }
        Ok(Self {
            base,
            key: Zeroizing::new(key),
        })
    }
    fn get(&self, url: Url) -> AppResult<Value> {
        if url.origin().ascii_serialization() != self.base {
            return Err("Unexpected API origin".into());
        }
        let resp = http::auth_agent(url.as_str())
            .get(url.as_str())
            .set("Accept", "application/json")
            .set("x-api-key", self.key.as_str())
            .timeout(Duration::from_secs(22))
            .call();
        let response=match resp{
            Ok(r) if r.status()==200=>r,
            Err(ureq::Error::Status(401|403,_))=>return Err("[CurseForge] HTTP 401/403. Check the API key and distribution policy. No fallback will be used.".into()),
            Err(ureq::Error::Status(429,_))=>return Err("[CurseForge] HTTP 429. Rate limited; try later.".into()),
            Err(ureq::Error::Status(code,_))=>return Err(format!("[CurseForge] HTTP {code}").into()),
            _=>return Err("[CurseForge] Connection failed or redirect refused".into())
        };
        let mut b = Vec::new();
        response.into_reader().take(8_388_609).read_to_end(&mut b)?;
        if b.len() > 8_388_608 {
            return Err("Oversize CurseForge response".into());
        }
        serde_json::from_slice(&b).map_err(|_| "Malformed CurseForge response".into())
    }
    pub fn search(
        &self,
        term: &str,
        kind: &str,
        sort: &str,
        category: Option<&str>,
        filter: &Filter<'_>,
    ) -> AppResult<Value> {
        let mut url = Url::parse(&format!("{}/v1/mods/search", self.base))?;
        let expected = class(kind)?;
        filter.apply(&mut url)?;
        url.query_pairs_mut()
            .append_pair("gameId", "432")
            .append_pair("classId", &expected.to_string())
            .append_pair("searchFilter", term)
            .append_pair(
                "sortField",
                match sort {
                    "downloads" => "6",
                    "newest" => "11",
                    "updated" => "3",
                    _ => "1",
                },
            )
            .append_pair("sortOrder", "desc");
        if let Some(cat) = category {
            url.query_pairs_mut()
                .append_pair("categoryId", &identifier(cat)?.to_string());
        }
        let result = self.get(url)?;
        let items: Vec<_> = result["data"]
            .as_array()
            .ok_or("Missing CurseForge results")?
            .iter()
            .filter(|p| {
                p["gameId"] == 432 && p["classId"] == expected && p["id"].as_u64().is_some()
            })
            .map(summary)
            .collect();
        Ok(
            json!({"page":filter.page,"total":result["pagination"]["totalCount"].as_u64(),"results":items}),
        )
    }
    fn project(&self, id: u64) -> AppResult<Value> {
        let p = self.get(Url::parse(&format!("{}/v1/mods/{id}", self.base))?)?["data"].take();
        if p["id"] != id || p["gameId"] != 432 {
            return Err("Expected a matching Minecraft project".into());
        }
        Ok(p)
    }
    pub fn detail(&self, id: u64, filter: &Filter<'_>) -> AppResult<Value> {
        let p = self.project(id)?;
        let mut url = Url::parse(&format!("{}/v1/mods/{id}/files", self.base))?;
        filter.apply(&mut url)?;
        let data = self.get(url)?;
        let files: Vec<_> = data["data"]
            .as_array()
            .ok_or("Missing CurseForge files")?
            .iter()
            .filter(|f| f["modId"] == id && f["id"].as_u64().is_some())
            .map(|f| file_info(&p, f))
            .collect();
        Ok(
            json!({"project":summary(&p),"files":files,"page":filter.page,"total":data["pagination"]["totalCount"].as_u64()}),
        )
    }
    pub fn install(&self, id: u64, file: u64, opt: Install<'_>) -> AppResult<Value> {
        let p = self.project(id)?;
        let f = self.get(Url::parse(&format!(
            "{}/v1/mods/{id}/files/{file}",
            self.base
        ))?)?["data"]
            .take();
        if f["modId"] != id
            || f["id"] != file
            || f["gameId"].as_u64().is_some_and(|game| game != 432)
        {
            return Err("Wrong CurseForge file, game or project".into());
        }
        let link = manual(id, file);
        if !available(&p, &f) {
            return Err(format!("Distribution unavailable or integrity metadata missing. Download manually if permitted: {link}").into());
        }
        let file_name = f["fileName"]
            .as_str()
            .ok_or("Missing CurseForge filename")?;
        util::validate_component(file_name)?;
        let kind = p["classId"].as_u64().ok_or("Missing project class")?;
        let dir = match kind {
            6 => "mods",
            12 => "resourcepacks",
            6552 => "shaderpacks",
            4471 => "",
            _ => return Err("This project class cannot be installed".into()),
        };
        if !file_name
            .to_ascii_lowercase()
            .ends_with(if kind == 6 { ".jar" } else { ".zip" })
        {
            return Err("Wrong file extension".into());
        }
        let sha = valid_sha(&f).ok_or("Missing SHA-1")?;
        let bytes = f["fileLength"].as_u64().ok_or("Missing file length")?;
        let download = f["downloadUrl"].as_str().ok_or("Missing download URL")?;
        fs::create_dir_all(opt.game_dir)?;
        let root = opt.game_dir.canonicalize()?;
        let versions = root.join("versions");
        instance::check_no_redirects(&root, &versions)?;
        fs::create_dir_all(&versions)?;
        let mut dest = None;
        if kind != 4471 {
            let target = opt
                .instance
                .ok_or("Select the installed instance with -v")?;
            util::validate_component(target)?;
            let instance_dir = versions.join(target);
            let path = instance_dir.join(dir).join(file_name);
            instance::check_no_redirects(&root, &path)?;
            if !instance_dir.join(format!("{target}.json")).is_file()
                && !instance_dir.join("instance.json").is_file()
            {
                return Err("Target instance not installed".into());
            }
            compatibility(&root, target, kind, &f, opt.loader)?;
            if path.exists() {
                return Err("Destination already exists. Move the old file after reviewing it; nothing was replaced.".into());
            }
            dest = Some(path);
        }
        let stage = tempfile::Builder::new()
            .prefix(".cf-")
            .tempdir_in(&versions)?;
        let staged = stage.path().join(file_name);
        http::download_file_sized(
            download,
            &staged,
            "CurseForge",
            Some(&sha),
            Some(bytes),
            2,
            false,
        )
        .map_err(|_| {
            format!(
                "CurseForge file unavailable or invalid. Nothing published. Manual page: {link}"
            )
        })?;
        if fs::metadata(&staged)?.len() != bytes || util::sha1_file(&staged)? != sha {
            return Err("File verification failed".into());
        }
        validate_archive(&staged, kind)?;
        if kind == 4471 {
            if modpack::inspect_modpack(&staged)?.format != modpack::ModpackFormat::CurseForge {
                return Err("Expected a CurseForge manifest".into());
            }
            let report = modpack::import_modpack(
                &root,
                &staged,
                &modpack::ModpackImportOptions {
                    name: opt.name,
                    manual_dir: opt.manual_dir,
                    threads: opt.threads,
                    cf_api_key: Some(self.key.to_string()),
                },
            )?;
            return Ok(
                json!({"instance":report.id,"base":report.base,"loader":report.loader,"files":report.files,"missing_files":report.missing_files,"file_id":file,"project_id":id}),
            );
        }
        let path = dest.ok_or("No destination")?;
        instance::check_no_redirects(&root, &path)?;
        fs::create_dir_all(path.parent().ok_or("Missing target folder")?)?;
        instance::check_no_redirects(&root, &path)?;
        fs::hard_link(&staged, &path).map_err(|_| {
            "Cannot publish atomically: file exists or filesystem does not support hard links."
        })?;
        Ok(
            json!({"path":path,"sha1":sha,"file_id":file,"project_id":id,"required_projects":required(&f)}),
        )
    }
}
fn compatibility(
    root: &Path,
    id: &str,
    kind: u64,
    f: &Value,
    selected: Option<&str>,
) -> AppResult<()> {
    let tags = f["gameVersions"]
        .as_array()
        .ok_or("Missing game version metadata")?;
    let has = |s: &str| {
        tags.iter()
            .filter_map(|t| t.as_str())
            .any(|name| name.eq_ignore_ascii_case(s))
    };
    if !has(&instance::instance_base(root, id)) {
        return Err("File does not list this Minecraft version".into());
    }
    if kind == 6 {
        let mut loaders = instance::InstanceManager::new(root).loaders(id);
        if let Some(marker) = instance::marker_for(root, id).and_then(|m| m.loader) {
            loaders.push(marker)
        }
        if let Some(l) = selected {
            loaders.retain(|v| v.eq_ignore_ascii_case(l));
        }
        if !loaders.iter().any(|v| loader(v).is_ok() && has(v)) {
            return Err("No matching loader on the selected instance".into());
        }
    }
    Ok(())
}
fn validate_archive(path: &Path, kind: u64) -> AppResult<()> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?).map_err(|_| "Invalid archive")?;
    let limit = util::ZipLimits::default();
    let mut budget = util::ZipBudget::new(limit);
    let mut recognized = false;
    let mut names = std::collections::HashSet::new();
    if zip.len() > limit.max_entries {
        return Err("Too many archive entries".into());
    }
    for i in 0..zip.len() {
        let mut item = zip.by_index(i).map_err(|_| "Invalid ZIP entry")?;
        let key = item.name().to_ascii_lowercase();
        if item.enclosed_name().is_none()
            || key.split(['/', '\\']).any(|s| s == "..")
            || item.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000)
            || !names.insert(key.clone())
        {
            return Err("Unsafe or duplicate archive entry".into());
        }
        if item.is_dir() {
            continue;
        }
        budget.admit(&item)?;
        let actual = io::copy(
            &mut item.by_ref().take(limit.max_file_bytes + 1),
            &mut io::sink(),
        )
        .map_err(|_| "Damaged ZIP data or CRC")?;
        if actual != item.size() {
            return Err("ZIP entry size mismatch".into());
        }
        budget.charge(actual)?;
        recognized |= match kind {
            6 => matches!(
                key.as_str(),
                "fabric.mod.json"
                    | "quilt.mod.json"
                    | "meta-inf/mods.toml"
                    | "meta-inf/neoforge.mods.toml"
                    | "mcmod.info"
            ),
            12 => key == "pack.mcmeta",
            6552 => key.starts_with("shaders/"),
            4471 => key == "manifest.json" || key.ends_with("/manifest.json"),
            _ => false,
        };
    }
    if !recognized {
        return Err("Archive does not match the selected project class".into());
    }
    Ok(())
}
fn display(value: &Value) {
    if let Some(items) = value["results"].as_array() {
        if items.is_empty() {
            println!("No matching projects / 没有匹配项目");
        }
        for p in items {
            println!(
                "  {:>8}  {} · {} ↓\n            {}",
                p["project_id"],
                p["name"].as_str().unwrap_or(""),
                p["downloads"],
                p["summary"].as_str().unwrap_or("")
            )
        }
    } else if let Some(files) = value["files"].as_array() {
        println!(
            "\n  {} · {}\n  {}",
            value["project"]["project_id"],
            value["project"]["name"].as_str().unwrap_or(""),
            value["project"]["summary"].as_str().unwrap_or("")
        );
        if files.is_empty() {
            println!("No matching files / 没有匹配文件");
        }
        for f in files {
            println!(
                "  {:>8}  {} · {} B\n            {}",
                f["file_id"],
                f["name"].as_str().unwrap_or(""),
                f["bytes"],
                f["tags"]
            );
            if f["required_projects"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
            {
                println!(
                    "            Requires / 依赖项目: {}",
                    f["required_projects"]
                )
            }
            if f["installable"] != true {
                println!(
                    "            Manual only / 手动下载: {}",
                    f["manual"].as_str().unwrap_or("")
                )
            }
        }
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(value).unwrap_or_default()
        );
        return;
    }
    println!(
        "  Page / 页 {} · Total / 共 {}",
        value["page"], value["total"]
    );
}
pub fn run(matches: &clap::ArgMatches, dir: &Path, selected: Option<&str>) -> AppResult<()> {
    let field = |k: &str| matches.get_one::<String>(k).map(String::as_str);
    let arg = field("QUERY").unwrap_or_default();
    let action = field("ACTION").unwrap_or_default();
    let api = Catalogue::new(field("cf-api-key"))?;
    let version = selected.map(|v| instance::instance_base(dir, v));
    let filter = Filter {
        version: version.as_deref(),
        loader: field("loader"),
        page: *matches.get_one("page").unwrap_or(&1),
        limit: *matches.get_one("limit").unwrap_or(&10),
    };
    let installing = matches.get_flag("install");
    let result = if action == "cf-search" {
        if installing
            || field("mod-version").is_some()
            || arg.trim().is_empty() && !matches.get_flag("browse")
        {
            return Err(
                "Use cf-search TERM or cf-search --browse. Select a project with cf-detail.".into(),
            );
        }
        api.search(
            arg,
            field("cf-kind").unwrap_or("mods"),
            field("sort").unwrap_or("relevance"),
            field("category"),
            &filter,
        )?
    } else if installing {
        if !matches.get_flag("yes") {
            return Err(
                "Preview with cf-detail PROJECT first. Installing an exact file requires --yes."
                    .into(),
            );
        }
        let file = identifier(field("mod-version").ok_or("Choose --mod-version FILE_ID")?)?;
        api.install(
            identifier(arg)?,
            file,
            Install {
                instance: selected,
                game_dir: dir,
                manual_dir: field("manual-dir").map(PathBuf::from),
                threads: *matches.get_one("threads").unwrap_or(&8),
                name: field("name").map(String::from),
                loader: field("loader"),
            },
        )?
    } else {
        if field("mod-version").is_some() {
            return Err("Use --mod-version FILE_ID with --install --yes".into());
        }
        api.detail(identifier(arg)?, &filter)?
    };
    if matches.get_flag("json") {
        println!("{result}")
    } else {
        display(&result)
    }
    Ok(())
}
pub fn interactive(dir: &Path, active: Option<&str>) -> AppResult<String> {
    let api = Catalogue::new(None)?;
    println!("\n  CurseForge  /  Minecraft · 432\n  Empty input cancels · 留空取消\n  1 Mods / 模组   2 Resources / 资源包   3 Shaders / 光影   4 Modpacks / 整合包");
    let kind = match prompt("Kind / 类型 [1–4]: ")?.as_str() {
        "1" => "mods",
        "2" => "resourcepacks",
        "3" => "shaders",
        "4" => "modpacks",
        _ => return Err("Unknown category".into()),
    };
    let term = prompt("Search / 关键词 (* = browse): ")?;
    let ver = active.map(|v| instance::instance_base(dir, v));
    let filter_version = if kind == "modpacks" {
        None
    } else {
        ver.as_deref()
    };
    let selected = if kind == "mods" {
        let s = prompt("Loader (fabric/forge/quilt/neoforge or *): ")?;
        (s != "*").then_some(s)
    } else {
        None
    };
    let mut filter = Filter {
        version: filter_version,
        loader: selected.as_deref(),
        page: 1,
        limit: 8,
    };
    println!(
        "  Instance / 实例: {} · MC: {}",
        active.unwrap_or("—"),
        filter_version.unwrap_or("*")
    );
    let id = loop {
        let data = api.search(
            if term == "*" { "" } else { &term },
            kind,
            "relevance",
            None,
            &filter,
        )?;
        display(&data);
        let choice = prompt("Project ID / 项目编号 (n/p): ")?;
        if choice == "n" {
            filter.page += 1;
            continue;
        }
        if choice == "p" {
            filter.page = filter.page.saturating_sub(1).max(1);
            continue;
        }
        let id = identifier(&choice)?;
        if !data["results"]
            .as_array()
            .is_some_and(|rs| rs.iter().any(|p| p["project_id"] == id))
        {
            return Err("Choose an ID from this page.".into());
        }
        break id;
    };
    filter.page = 1;
    let file = loop {
        let data = api.detail(id, &filter)?;
        if data["project"]["class_id"] != class(kind)? {
            return Err("Project changed category. Search again.".into());
        }
        display(&data);
        let choice = prompt("File ID / 文件编号 (n/p): ")?;
        if choice == "n" {
            filter.page += 1;
            continue;
        }
        if choice == "p" {
            filter.page = filter.page.saturating_sub(1).max(1);
            continue;
        }
        let f = identifier(&choice)?;
        let row = data["files"]
            .as_array()
            .and_then(|rs| rs.iter().find(|v| v["file_id"] == f))
            .ok_or("Choose a file from this page.")?;
        if row["installable"] != true {
            return Err(format!("Manual download / 手动下载: {}", manual(id, f)).into());
        }
        break f;
    };
    let name = if kind == "modpacks" {
        Some(prompt("New instance / 新实例名: ")?)
    } else {
        None
    };
    println!(
        "  {id} / {file} → {}. Dependencies are not automatically installed / 依赖需要单独安装。",
        name.as_deref()
            .or(active)
            .ok_or("Choose a target instance")?
    );
    if prompt("Install / 安装? [y/N] ")? != "y" {
        return Err("Cancelled".into());
    }
    let report = api.install(
        id,
        file,
        Install {
            game_dir: dir,
            instance: active,
            name,
            manual_dir: None,
            threads: 8,
            loader: selected.as_deref(),
        },
    )?;
    display(&report);
    let missing = report["missing_files"].as_array().map_or(0, Vec::len);
    if missing > 0 {
        let _ = prompt("Manual downloads required · 需手动下载，按 Enter 返回 ");
        return Ok(format!(
            "CurseForge · {missing} manual downloads / 需手动下载"
        ));
    }
    Ok(format!("CurseForge · Installed / 已安装 {id}/{file}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distribution_policy_and_url_guards() {
        let mut f = json!({"downloadUrl":"https://edge.forgecdn.net/files/1/a.jar","isAvailable":true,"hashes":[{"algo":1,"value":"0".repeat(40)}],"fileLength":1});
        assert!(available(&json!({}), &f));
        assert!(!available(&json!({"allowModDistribution":false}), &f));
        for url in [
            "http://edge.forgecdn.net/x",
            "https://forgecdn.net.host.test/",
            "https://in.test@edge.forgecdn.net/x",
            "https://evil.tld/",
            "http://localhost:8000/x",
            "",
        ] {
            f["downloadUrl"] = url.into();
            assert!(!available(&json!({}), &f));
        }
        f["downloadUrl"] = Value::Null;
        assert!(!available(&json!({}), &f));
    }
    #[test]
    fn filters_and_boundaries() {
        let mut url = Url::parse(API).unwrap();
        let mut f = Filter {
            version: Some("1.21"),
            loader: Some("fabric"),
            page: 2,
            limit: 10,
        };
        f.apply(&mut url).unwrap();
        assert_eq!(
            url.query().unwrap(),
            "index=10&pageSize=10&gameVersion=1.21&modLoaderType=4"
        );
        f.page = u32::MAX;
        assert!(f.apply(&mut url).is_err());
        assert_eq!(class("shaders").unwrap(), 6552);
        assert_eq!(loader("neoforge").unwrap(), 6);
    }
}
