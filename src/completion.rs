//! Offline completion. No launcher initialization, network, credentials or writes.
use crate::{mod_manager::ModManager, util};
use std::{collections::HashSet, fs, path::Path};

pub const SHELLS: &[&str] = &["bash", "zsh", "fish", "powershell", "pwsh", "elvish"];
pub fn script(shell: &str) -> Option<&'static str> {
    Some(match shell {
        "bash" => include_str!("completion/bash"),
        "zsh" => include_str!("completion/zsh"),
        "fish" => include_str!("completion/fish"),
        "powershell" | "pwsh" => include_str!("completion/powershell"),
        "elvish" => include_str!("completion/elvish"),
        _ => return None,
    })
}
fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| v.to_string()).collect()
}
fn instances(root: &Path) -> Vec<String> {
    ModManager::list_installed_versions(root)
        .into_iter()
        .rev()
        .filter(|s| util::validate_component(s).is_ok())
        .collect()
}
// Read only the cached IDs. The normal version manager may refresh over HTTP.
fn download_versions(root: &Path) -> Vec<String> {
    #[derive(serde::Deserialize)]
    struct Manifest {
        versions: Vec<Version>,
    }
    #[derive(serde::Deserialize)]
    struct Version {
        id: String,
    }
    let mut ids = instances(root);
    let path = root.join("version_manifest_v2.json");
    if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 8 * 1024 * 1024) {
        if let Some(manifest) = fs::read(path)
            .ok()
            .and_then(|data| serde_json::from_slice::<Manifest>(&data).ok())
        {
            let mut seen: HashSet<_> = ids.iter().cloned().collect();
            ids.extend(
                manifest
                    .versions
                    .into_iter()
                    .map(|v| v.id)
                    .filter(|id| util::validate_component(id).is_ok() && seen.insert(id.clone())),
            );
        }
    }
    ids
}
pub fn save(script: &str, path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(script.as_bytes())?;
    file.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}
fn paths(prefix: &str, folders_only: bool) -> Vec<String> {
    let split = prefix.rfind(std::path::is_separator).map_or(0, |n| n + 1);
    let (base, part) = prefix.split_at(split);
    let dir = if base.is_empty() { "." } else { base };
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !name.starts_with(part) || name.starts_with('.') && !part.starts_with('.') {
                return None;
            }
            let folder = entry.path().is_dir();
            if folders_only && !folder {
                return None;
            }
            let mut value = format!("{base}{name}");
            if folder {
                value.push(std::path::MAIN_SEPARATOR)
            }
            Some(value)
        })
        .collect()
}
fn query(action: &str, root: &Path, version: Option<&str>, prefix: &str) -> Vec<String> {
    let folder = match action {
        "completions" => return strings(SHELLS),
        "select" | "config" | "rename-version" | "copy-version" | "delete-version"
        | "remove-version" | "backup" | "diagnose" | "export-modpack" => return instances(root),
        "ping" | "remove-server" => return servers(root),
        "import" | "import-save" | "import-modpack" | "import-shader" | "import-resourcepack" => {
            return paths(prefix, false)
        }
        "restore-backup" if prefix.is_empty() => {
            return crate::instance::InstanceManager::new(root)
                .list_backups()
                .into_iter()
                .filter_map(|(p, _, _)| p.into_os_string().into_string().ok())
                .collect()
        }
        "restore-backup" => return paths(prefix, false),
        "enable-mod" | "disable-mod" | "uninstall-mod" => "mods",
        "backup-save" | "delete-save" => "saves",
        "enable-resourcepack" | "disable-resourcepack" | "delete-resourcepack" => "resourcepacks",
        "enable-shader" | "delete-shader" => "shaderpacks",
        _ => return vec![],
    };
    let selected = match version {
        Some(id) => Some(id.to_owned()),
        None => match crate::selection::active(root) {
            Ok(id) => id,
            Err(_) => return vec![],
        },
    };
    let Some(id) = selected.or_else(|| instances(root).into_iter().next()) else {
        return vec![];
    };
    if util::validate_component(&id).is_err() {
        return vec![];
    }
    let dir = root.join("versions").join(id).join(folder);
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let kind = entry.file_type().ok()?;
            let valid = match action {
                "enable-mod" => kind.is_file() && name.ends_with(".jar.disabled"),
                "disable-mod" => kind.is_file() && name.ends_with(".jar"),
                "uninstall-mod" => {
                    kind.is_file() && (name.ends_with(".jar") || name.ends_with(".jar.disabled"))
                }
                "backup-save" | "delete-save" => {
                    kind.is_dir() && entry.path().join("level.dat").is_file()
                }
                _ => kind.is_dir() || kind.is_file() && name.to_ascii_lowercase().ends_with(".zip"),
            };
            (valid && util::validate_component(&name).is_ok()).then_some(name)
        })
        .collect()
}
fn servers(root: &Path) -> Vec<String> {
    let Ok(meta) = fs::symlink_metadata(crate::servers::bookmarks_path(root)) else {
        return vec![];
    };
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return vec![];
    }
    crate::servers::list_bookmarks(root)
        .into_iter()
        .map(|s| s.address)
        .collect()
}
/// Both the full-screen field editor and the shell ask for the same candidates.
pub fn values(
    action: &str,
    key: &str,
    root: &Path,
    version: Option<&str>,
    prefix: &str,
) -> Vec<String> {
    let mut values = match key {
        "QUERY" => query(action, root, version, prefix),
        "--version"
            if matches!(
                action,
                "download"
                    | "install-forge"
                    | "install-fabric"
                    | "install-quilt"
                    | "install-neoforge"
            ) =>
        {
            let mut versions = download_versions(root);
            if action == "download" {
                versions.extend(strings(&["latest", "latest-snapshot"]))
            }
            versions
        }
        "--version" => instances(root),
        "--server" => servers(root),
        "--ram" => strings(&["1G", "2G", "4G", "6G", "8G", "12G", "16G"]),
        "--java-major" => strings(&["8", "17", "21", "25"]),
        "--threads" => strings(&["4", "8", "16", "32", "64"]),
        "--dir" | "--manual-dir" => paths(prefix, true),
        "--java" | "--output" => paths(prefix, false),
        _ => crate::build_cli()
            .get_arguments()
            .find(|a| a.get_long() == key.strip_prefix("--") && a.get_long().is_some())
            .map(|arg| {
                arg.get_possible_values()
                    .iter()
                    .map(|v| v.get_name().to_owned())
                    .collect()
            })
            .unwrap_or_default(),
    };
    values.retain(|v| !v.is_empty() && v.starts_with(prefix) && !v.chars().any(char::is_control));
    if key != "--version" {
        values.sort_unstable();
    }
    values.dedup();
    values
}

fn option<'a>(cli: &'a clap::Command, word: &str) -> Option<&'a clap::Arg> {
    cli.get_arguments().find(|arg| {
        arg.get_long()
            .is_some_and(|name| word.strip_prefix("--") == Some(name))
            || arg
                .get_short()
                .is_some_and(|ch| word.len() == 2 && word.starts_with('-') && word.ends_with(ch))
    })
}
// Support both --loader=fabric and -lfabric without slicing arbitrary UTF-8.
fn attached<'a>(cli: &clap::Command, word: &'a str) -> Option<(&'a str, &'a str)> {
    if let Some((flag, value)) = word.split_once('=') {
        if option(cli, flag).is_some() {
            return Some((flag, value));
        }
    }
    let (flag, value) = word.split_at_checked(2)?;
    if !value.is_empty() && option(cli, flag)?.get_action().takes_values() {
        Some((flag, value))
    } else {
        None
    }
}
pub fn candidates(prefix: &str, words: &[String]) -> Vec<String> {
    let mut cli = crate::build_cli();
    cli.build();
    let mut root = util::default_game_dir();
    let mut version = None;
    let mut pending = None;
    let mut positional = false;
    let mut args = Vec::new();
    let mut used = HashSet::new();
    for word in words {
        let (key, value) = if let Some(key) = pending.take() {
            (key, word.as_str())
        } else if positional {
            args.push(word.as_str());
            continue;
        } else if word == "--" {
            positional = true;
            continue;
        } else if word.starts_with('-') {
            let (flag, value) = if let Some((flag, value)) = attached(&cli, word) {
                (flag, Some(value))
            } else {
                (word.as_str(), None)
            };
            let Some(arg) = option(&cli, flag) else {
                continue;
            };
            let key = arg.get_long().unwrap_or_default();
            used.insert(key);
            for group in cli.get_groups() {
                if !group.clone().is_multiple() && group.get_args().any(|id| id == arg.get_id()) {
                    used.extend(group.get_args().map(|id| id.as_str()));
                }
            }
            for other in cli.get_arg_conflicts_with(arg) {
                if let Some(name) = other.get_long() {
                    used.insert(name);
                }
            }
            if !arg.get_action().takes_values() {
                continue;
            }
            let Some(v) = value else {
                pending = Some(key);
                continue;
            };
            (key, v)
        } else {
            args.push(word.as_str());
            continue;
        };
        match key {
            "dir" => root = value.into(),
            "version" => version = Some(value),
            _ => (),
        }
    }
    let action = args.first().copied().unwrap_or("");
    if let Some(key) = pending {
        return values(action, &format!("--{key}"), &root, version, prefix);
    }
    if !positional && prefix.starts_with('-') {
        if let Some((flag, part)) = attached(&cli, prefix) {
            let head = &prefix[..prefix.len() - part.len()];
            let Some(key) = option(&cli, flag).and_then(|a| a.get_long()) else {
                return vec![];
            };
            return values(action, &format!("--{key}"), &root, version, part)
                .into_iter()
                .map(|v| format!("{head}{v}"))
                .collect();
        }
        let mut out = vec![];
        for a in cli.get_arguments() {
            let Some(name) = a.get_long() else { continue };
            if used.contains(name) || a.is_hide_set() {
                continue;
            }
            if let Some(ch) = a.get_short() {
                out.push(format!("-{ch}"))
            }
            out.push(format!("--{name}"));
        }
        out.retain(|s| s.starts_with(prefix));
        let order = preferred(action);
        out.sort_by_key(|s| order.iter().position(|k| k == s).unwrap_or(order.len()));
        return out;
    }
    if args.is_empty() {
        return cli
            .get_arguments()
            .find(|a| a.get_id() == "ACTION")
            .unwrap()
            .get_possible_values()
            .iter()
            .map(|v| v.get_name().to_string())
            .filter(|s| s.starts_with(prefix))
            .collect();
    }
    let mut choices = if args.len() == 1 || action == "import" {
        values(action, "QUERY", &root, version, prefix)
    } else {
        vec![]
    };
    if !positional && prefix.is_empty() && choices.is_empty() {
        choices.extend(
            preferred(action)
                .iter()
                .filter(|k| {
                    k.starts_with("--")
                        && !matches!(**k, "--yes" | "--apply")
                        && !used.contains(&k[2..])
                })
                .map(|k| k.to_string()),
        );
    }
    choices
}

/// Rank likely options without excluding flags added later to the CLI.
pub fn preferred(action: &str) -> &'static [&'static str] {
    match action {
        "completions" => &["QUERY", "--output"],
        "remove-version" | "delete-version" => &[
            "QUERY",
            "--version",
            "--dry-run",
            "--keep-mods",
            "--keep-saves",
            "--yes",
            "--json",
        ],
        "copy-version" | "rename-version" => &["QUERY", "--version", "--name"],
        "backup" => &["QUERY", "--version", "--with-mods"],
        "restore-backup" => &["QUERY", "--version"],
        "backup-save" => &["--version", "QUERY", "--output"],
        "delete-save" | "delete-shader" | "delete-resourcepack" => &["--version", "QUERY", "--yes"],
        "enable-mod" | "disable-mod" => &["--version", "QUERY", "--all"],
        "uninstall-mod" => &["--version", "QUERY"],
        "list-mods" => &["--version", "--detail", "--json"],
        "list-saves" | "list-resourcepacks" | "list-shaders" => &["--version", "--json"],
        "list-versions" | "list-backups" => &["--json"],
        "options" => &[
            "--version",
            "QUERY",
            "EXTRA",
            "--filter",
            "--preset",
            "--json",
        ],
        "install-java" => &["--java-major", "--version"],
        "offline" => &["QUERY"],
        "ping" | "remove-server" => &["QUERY", "--json"],
        "add-server" => &["QUERY", "--name", "--json"],
        "login" => &["--check", "--manual-callback", "--lang", "--json"],
        "microsoft-client" => &["QUERY", "--reset", "--lang", "--json", "--yes"],
        "play" | "launch" => &[
            "--version",
            "--loader",
            "--ram",
            "--java",
            "--server",
            "--dry-run",
            "--jvm-args",
        ],
        "download" => &[
            "--version",
            "--threads",
            "--official",
            "--bmcl",
            "--no-assets",
        ],
        "select" => &["QUERY", "--reset", "--json", "--dry-run"],
        "config" => &[
            "--version",
            "--notes",
            "--ram",
            "--gc",
            "--server",
            "--reset",
        ],
        "import" => &["QUERY", "EXTRA", "--version", "--dry-run"],
        "logs" => &["--version", "--errors", "--crash", "--filter"],
        "servers" => &["--ping", "--json"],
        "accounts" | "list-installed" | "stats" | "doctor" => &["--json"],
        a if a.starts_with("cf-") => &[
            "QUERY",
            "--cf-kind",
            "--version",
            "--loader",
            "--cf-api-key",
            "--json",
        ],
        a if a.contains("search") => &[
            "QUERY",
            "--version",
            "--loader",
            "--browse",
            "--category",
            "--limit",
            "--interactive",
        ],
        "update-mods" => &["--version", "--loader", "--all", "--apply"],
        "prune" => &["--yes", "--json"],
        "repair" => &["--version", "--deep", "--yes", "--json"],
        "wizard" | "init" => &["--lang"],
        "logout" | "list-loaders" | "list-java" | "speedtest" => &["--verbose"],
        "disable-shader" => &["--version"],
        "enable-shader"
        | "enable-resourcepack"
        | "disable-resourcepack"
        | "import-save"
        | "import-resourcepack"
        | "import-shader" => &["--version", "QUERY"],
        "install-fabric" | "install-quilt" | "install-forge" | "install-neoforge" => {
            &["--version", "--loader-version", "--java"]
        }
        "import-modpack" => &[
            "QUERY",
            "--name",
            "--install-loader",
            "--manual-dir",
            "--cf-api-key",
            "--threads",
        ],
        "export-modpack" => &["--version", "QUERY", "--loader", "--output"],
        "diagnose" => &["--version", "QUERY", "--json"],
        "install-mod" => &[
            "QUERY",
            "--version",
            "--loader",
            "--mod-version",
            "--no-deps",
            "--yes",
        ],
        "detail" | "project" | "info" => &[
            "QUERY",
            "--version",
            "--loader",
            "--install",
            "--channel",
            "--json",
        ],
        "download-resourcepack" | "download-shader" | "download-datapack" | "download-modpack" => {
            &[
                "QUERY",
                "--version",
                "--mod-version",
                "--enable",
                "--install-loader",
            ]
        }
        "tui" | "ui" => &[
            "--version",
            "--lang",
            "--theme",
            "--mode",
            "--reduced-motion",
            "--no-splash",
        ],
        _ => &["QUERY", "--version", "--loader", "--dry-run", "--json"],
    }
}
