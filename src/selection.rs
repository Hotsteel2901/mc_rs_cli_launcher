//! The CLI and TUI share one selection per game directory.
use crate::{mod_manager::ModManager, tui::config::Settings, util};
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, IsTerminal, Write},
    path::Path,
};

fn read(root: &Path) -> Result<Value, String> {
    let path = Settings::path(root);
    if fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file() || m.len() > 4 * 1024 * 1024) {
        return Err(format!("Invalid settings file: {}", path.display()));
    }
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_value::<Settings>(value.clone())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(value)
}

pub fn saved(root: &Path) -> Result<Option<String>, String> {
    Ok(read(root)?["active_version"].as_str().map(str::to_owned))
}

pub fn check(root: &Path, id: &str) -> Result<(), String> {
    util::validate_component(id)?;
    let dir = root.join("versions").join(id);
    if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir())
        || !fs::symlink_metadata(dir.join(format!("{id}.json"))).is_ok_and(|m| m.is_file())
    {
        return Err(format!(
            "Instance '{id}' is unavailable / 实例不可用. Use select <ID> or select --reset."
        ));
    }
    Ok(())
}

pub fn active(root: &Path) -> Result<Option<String>, String> {
    let id = saved(root)?;
    if let Some(id) = &id {
        check(root, id)?;
    }
    Ok(id)
}

pub fn save(root: &Path, id: Option<&str>) -> Result<(), String> {
    if let Some(id) = id {
        check(root, id)?;
    }
    let mut data = read(root)?;
    if data["active_version"].as_str() != id {
        data["active_loader"] = Value::Null;
        data["active_version"] = json!(id);
        util::atomic_write(
            &Settings::path(root),
            &serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn uses_active(action: &str, has_query: bool) -> bool {
    match action {
        "config" | "diagnose" | "backup" | "export-modpack" | "rename-version" | "copy-version" => {
            !has_query
        }
        "play"
        | "launch"
        | "list-mods"
        | "disable-mod"
        | "enable-mod"
        | "uninstall-mod"
        | "install-mod"
        | "update-mods"
        | "optimize-mods"
        | "install-fabric"
        | "install-quilt"
        | "install-forge"
        | "install-neoforge"
        | "search"
        | "search-more"
        | "detail"
        | "info"
        | "project"
        | "cf-detail"
        | "cf-search"
        | "search-resourcepacks"
        | "search-shaders"
        | "search-datapacks"
        | "download-resourcepack"
        | "download-shader"
        | "download-datapack"
        | "list-saves"
        | "backup-save"
        | "import-save"
        | "delete-save"
        | "list-resourcepacks"
        | "enable-resourcepack"
        | "disable-resourcepack"
        | "import-resourcepack"
        | "delete-resourcepack"
        | "list-shaders"
        | "enable-shader"
        | "disable-shader"
        | "import-shader"
        | "delete-shader"
        | "import"
        | "options"
        | "logs"
        | "list-java"
        | "servers" => true,
        _ => false,
    }
}

pub fn run(root: &Path, m: &clap::ArgMatches) -> Result<(), String> {
    let query = m.get_one::<String>("QUERY");
    let version = m.get_one::<String>("version");
    let reset = m.get_flag("reset");
    let json = m.get_flag("json");
    let preview = m.get_flag("dry-run");
    let interactive = m.get_flag("interactive");
    let mut target = query.or(version).cloned();
    if m.contains_id("EXTRA")
        || query.is_some() && version.is_some() && query != version
        || reset && target.is_some()
        || interactive && (json || reset || target.is_some())
    {
        return Err("Use select [ID | -v ID | --reset | -I] [--json] [--dry-run]".into());
    }
    let old = saved(root)?;
    let ids: Vec<_> = ModManager::list_installed_versions(root)
        .into_iter()
        .rev()
        .filter(|id| check(root, id).is_ok())
        .collect();
    if target.is_none() && !reset && !json {
        println!("Active / 当前实例  {}", old.as_deref().unwrap_or("auto"));
        for (i, id) in ids.iter().enumerate() {
            println!(
                " {} {:>3}  {id}",
                if old.as_ref() == Some(id) { "*" } else { " " },
                i + 1
            );
        }
        if ids.is_empty() {
            println!("No instances / 暂无实例");
            return Ok(());
        }
        if interactive || io::stdin().is_terminal() && io::stdout().is_terminal() {
            print!("Select number / 输入序号 (Enter = cancel) > ");
            io::stdout().flush().map_err(|e| e.to_string())?;
            let mut line = String::new();
            io::stdin()
                .read_line(&mut line)
                .map_err(|e| e.to_string())?;
            if line.trim().is_empty() {
                return Ok(());
            }
            let idx = line
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|i| i.checked_sub(1));
            target = Some(
                idx.and_then(|i| ids.get(i))
                    .ok_or("Invalid choice / 序号无效")?
                    .clone(),
            );
        } else {
            return Ok(());
        }
    }
    if let Some(id) = &target {
        check(root, id)?;
    }
    let change = reset || target.is_some();
    if change && !preview {
        save(root, target.as_deref())?;
    }
    let current = if change && !preview { &target } else { &old };
    if json {
        println!(
            "{}",
            json!({"active_version":current,"instances":ids,"dry_run":preview,"target":target,"available":current.as_ref().is_none_or(|id|ids.contains(id))})
        );
    } else {
        println!(
            "{}  {}",
            if preview {
                "Preview / 预览"
            } else {
                "Active / 当前实例"
            },
            target.as_deref().unwrap_or("auto")
        );
    }
    Ok(())
}
