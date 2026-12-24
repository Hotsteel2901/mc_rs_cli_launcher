//! MC CLI Launcher -- Rust rewrite
//!
//! Simple Minecraft CLI launcher: Microsoft login, offline mode,
//! Fabric/Forge/NeoForge loaders, and Modrinth mods.

mod account;
mod asset_import;
mod auth;
mod completion;
mod content;
mod curseforge;
mod diagnose;
mod discover;
mod error;
mod fabric;
mod forge;
mod http;
mod installer;
mod instance;
mod java;
mod launcher;
pub mod log;
mod maintenance;
mod mod_manager;
mod modpack;
mod modrinth;
mod ms_setup;
mod neoforge;
mod ping;
mod progress;
mod quilt;
mod selection;
mod servers;
mod tui;
mod update;
mod util;
mod verify;
mod version;
mod yggdrasil;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::parser::ValueSource;
use clap::{arg, value_parser, ArgAction, Command};

use crate::auth::MicrosoftAuth;
use crate::content::{game_mode_label, ContentManager};
use crate::fabric::FabricManager;
use crate::forge::ForgeManager;
use crate::http::SourceMode;
use crate::instance::InstanceManager;
use crate::launcher::MinecraftLauncher;
use crate::mod_manager::{DependencyMode, ModManager};
use crate::modrinth as mr;
use crate::neoforge::NeoForgeManager;
use crate::quilt::QuiltManager;
use crate::version::VersionManager;

/// Parse a RAM string like "4G", "2048M", or plain integer in MB.
fn parse_ram(value: &str) -> Result<u32, String> {
    let original = value.trim();
    let upper = original.to_ascii_uppercase();
    // Accept the same grammar as the old regex: decimal number + optional
    // G/GB/M/MB. Parsing by hand avoids compiling a regex for every CLI run.
    let (number, scale) = if let Some(rest) = upper.strip_suffix("GB") {
        (rest, 1024.0)
    } else if let Some(rest) = upper.strip_suffix('G') {
        (rest, 1024.0)
    } else if let Some(rest) = upper.strip_suffix("MB") {
        (rest, 1.0)
    } else if let Some(rest) = upper.strip_suffix('M') {
        (rest, 1.0)
    } else {
        (upper.as_str(), 1.0)
    };
    let number = number.trim();
    if number.is_empty()
        || number.matches('.').count() > 1
        || !number.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return Err(format!(
            "Invalid RAM value: '{original}'. Use format like 4G, 2048M, or a plain number."
        ));
    }
    let num: f64 = number.parse().map_err(|_| {
        format!("Invalid RAM value: '{original}'. Use format like 4G, 2048M, or a plain number.")
    })?;
    let mb = num * scale;
    if !mb.is_finite() || mb < util::MIN_RAM_MB as f64 || mb > util::MAX_RAM_MB as f64 {
        return Err(format!(
            "RAM must be between {} MB and {} MB",
            util::MIN_RAM_MB,
            util::MAX_RAM_MB
        ));
    }
    Ok(mb as u32)
}

fn parse_server_arg(value: &str) -> Result<String, String> {
    crate::launcher::parse_server(value)?;
    Ok(value.to_string())
}

/// Split a command-line fragment into arguments, honouring single/double quotes.
fn split_args(value: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut has_content = false;
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(active) if ch == active => quote = None,
            Some(_) => {
                current.push(ch);
                has_content = true;
            }
            None => match ch {
                '\'' | '"' => {
                    quote = Some(ch);
                    has_content = true;
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                        has_content = true;
                    }
                }
                c if c.is_whitespace() => {
                    if has_content {
                        args.push(std::mem::take(&mut current));
                        has_content = false;
                    }
                }
                c => {
                    current.push(c);
                    has_content = true;
                }
            },
        }
    }
    if quote.is_some() {
        return Err("Unterminated quote in --jvm-args".into());
    }
    if has_content {
        args.push(current);
    }
    Ok(args)
}

fn parse_component(value: &str) -> Result<String, String> {
    util::validate_component(value)?;
    Ok(value.to_string())
}

fn parse_threads(value: &str) -> Result<usize, String> {
    let n = value
        .parse::<usize>()
        .map_err(|_| "Threads must be an integer from 1 to 64")?;
    if !(1..=64).contains(&n) {
        return Err("Threads must be from 1 to 64".into());
    }
    Ok(n)
}

/// Repository locations shown by `--about` and by the TUI About screen. Both
/// hosts keep the same repository name.
const GITHUB_REPO: &str = "https://github.com/Hotsteel2901/mc_rs_cli_launcher";
const CODEBERG_REPO: &str = "https://codeberg.org/hotsteel/mc_rs_cli_launcher";

fn print_about() {
    let bold = |text: &str| crate::log::clr("\x1b[1m", text);
    let accent = |text: &str| crate::log::clr("\x1b[92m", text);
    let dim = |text: &str| crate::log::clr("\x1b[90m", text);
    let row = |label: &str, value: String| println!("  {:<9}{}", bold(label), value);
    println!();
    println!(
        "  {} {}",
        bold("Hot-RS-Launcher"),
        dim(env!("CARGO_PKG_VERSION"))
    );
    println!(
        "  {}",
        dim("A Rust Minecraft launcher: Microsoft/offline accounts, Fabric/Forge/NeoForge,")
    );
    println!(
        "  {}",
        dim("Modrinth mods and an optional full-screen terminal UI.")
    );
    println!();
    row("Author", "Hotsteel2901".into());
    row(
        "GitHub",
        format!("{}  (@Hotsteel2901)", accent(GITHUB_REPO)),
    );
    row(
        "Codeberg",
        format!("{}  (@hotsteel)", accent(CODEBERG_REPO)),
    );
    row("License", "GPL-3.0-only".into());
    println!();
    println!(
        "  {}",
        dim("Both repositories use the same name: mc_rs_cli_launcher")
    );
    println!();
}

fn build_cli() -> Command {
    Command::new("hot-rs-launcher")
        .disable_version_flag(true)
        .version(env!("CARGO_PKG_VERSION"))
        .about(
            "Hot-RS-Launcher -- a Rust Minecraft launcher: Microsoft, instance-bound external or offline accounts; \
             Fabric/Quilt/Forge/NeoForge, Modrinth, CurseForge and optional terminal UI",
        )
        .after_help(
            "Examples:\n  \
             hot-rs-launcher completions bash            # Shell integration: bash/zsh/fish/powershell/elvish\n  \
             hot-rs-launcher tui --lang en --mode guided --no-splash\n  \
             hot-rs-launcher tui --lang zh --reduced-motion\n  \
             hot-rs-launcher microsoft-client CLIENT_UUID # Save approved public ID in this --dir\n  \
             hot-rs-launcher microsoft-client --json     # Local source only; --reset clears saved ID\n  \
             hot-rs-launcher login --check --json  # Offline client check, NOT a sign-in\n  \
             hot-rs-launcher login-yggdrasil -v 1.21.4    # Trusted provider; instance only\n  \
             hot-rs-launcher cf-search sodium -v 1.21.4 --loader fabric --json\n  \
             hot-rs-launcher login                       # Microsoft login (browser)\n  \
             hot-rs-launcher login --manual-callback         # Browser login via pasted redirect URL\n  \
             hot-rs-launcher offline Steve               # Offline mode\n  \
             hot-rs-launcher play                        # Launch with saved account\n  \
             hot-rs-launcher play -v 1.21.4              # Launch specific version\n  \
             hot-rs-launcher play -v 1.21.4 --ram 4G     # Allocate 4 GB RAM\n  \
             hot-rs-launcher play --fabric               # Launch with Fabric\n  \
             hot-rs-launcher play --forge                # Launch with Forge\n  \
             hot-rs-launcher play --neoforge             # Launch with NeoForge\n  \
             hot-rs-launcher accounts                    # Show saved accounts\n  \
             hot-rs-launcher download                    # Download latest version\n  \
             hot-rs-launcher download -v 1.20.1 --no-assets\n  \
             hot-rs-launcher list-versions               # List all MC versions\n  \
             hot-rs-launcher list-loaders                # List all mod loaders\n  \
             hot-rs-launcher search sodium               # Search mods on Modrinth\n  \
             hot-rs-launcher search-more sodium          # Detailed mod info\n  \
             hot-rs-launcher install-fabric -v 1.21.4    # Install Fabric\n  \
             hot-rs-launcher install-forge -v 1.20.1     # Install Forge\n  \
             hot-rs-launcher install-neoforge -v 1.21.4  # Install NeoForge\n  \
             hot-rs-launcher install-mod sodium -v 1.21.4\n  \
             hot-rs-launcher select [ID]                 # Choose default instance for CLI and TUI\n  \
             hot-rs-launcher list-installed              # List installed versions\n  \
             hot-rs-launcher list-mods -v 1.21.4         # List mods\n  \
             hot-rs-launcher disable-mod sodium -v 1.21.4\n  \
             hot-rs-launcher enable-mod sodium -v 1.21.4\n  \
             hot-rs-launcher uninstall-mod sodium -v 1.21.4\n  \
             hot-rs-launcher logout                      # Clear saved session\n  \
             hot-rs-launcher list-java                   # Show detected Java runtimes\n  \
             hot-rs-launcher install-java --java-major 21\n  \
             hot-rs-launcher remove-version -v 1.20.1 --keep-saves --dry-run\n  \
             hot-rs-launcher rename-version -v 1.21.4 --name my-pack\n  \
             hot-rs-launcher export-modpack -v 1.21.4 -o pack.mrpack\n  \
             hot-rs-launcher import-modpack pack.mrpack\n  \
             hot-rs-launcher update-mods -v 1.21.4 --apply\n  \
             hot-rs-launcher backup -v 1.21.4 --with-mods\n  \
             hot-rs-launcher diagnose -v 1.21.4          # Analyze the latest crash\n  \
             hot-rs-launcher play --dry-run --gc g1       # Print the command only\n  \
             hot-rs-launcher list-saves -v 1.21.4         # List worlds\n  \
             hot-rs-launcher backup-save 'My World' -v 1.21.4\n  \
             hot-rs-launcher import-save ./MyWorld.zip -v 1.21.4\n  \
             hot-rs-launcher list-resourcepacks -v 1.21.4\n  \
             hot-rs-launcher enable-resourcepack MyPack.zip -v 1.21.4\n  \
             hot-rs-launcher import-resourcepack ./MyPack.zip -v 1.21.4\n  \
             hot-rs-launcher search --browse -v 1.21.4    # Browse popular mods\n  \
             hot-rs-launcher search --browse --category optimization -v 1.21.4\n  \
             hot-rs-launcher search-resourcepacks -v 1.21.4\n  \
             hot-rs-launcher download-resourcepack translations-for-sodium -v 1.21.4 --enable\n  \
             hot-rs-launcher search-shaders -v 1.21.4     # Shows Iris/OptiFine support\n  \
             hot-rs-launcher download-shader bsl-shaders -v 1.21.4 --enable\n  \
             hot-rs-launcher list-shaders -v 1.21.4\n  \
             hot-rs-launcher optimize-mods -v 1.21.4 --limit 8\n  \
             hot-rs-launcher optimize-mods -v 1.21.4 --apply --yes\n  \
             hot-rs-launcher install-quilt -v 1.21.4     # Install Quilt\n  \
             hot-rs-launcher config -v 1.21.4 --ram 6G --gc zgc\n  \
             hot-rs-launcher speedtest                   # Benchmark Mojang vs BMCLAPI\n  \
             hot-rs-launcher ping mc.hypixel.net         # Ping a Minecraft server\n  \
             hot-rs-launcher servers --ping              # List & ping saved servers concurrently\n  \
             hot-rs-launcher add-server mc.example.com --name Survival\n  \
             hot-rs-launcher logs -v 1.21.4 --errors     # Inspect game logs & errors\n  \
             hot-rs-launcher options -v 1.21.4 renderDistance=16 maxFps=144\n  \
             hot-rs-launcher options -v 1.21.4 --preset performance\n  \
             hot-rs-launcher stats                       # Disk usage & playtime breakdown\n  \
             hot-rs-launcher import ./pack.zip ./mod.jar # Auto-detect & import dropped assets\n  \
             hot-rs-launcher wizard                      # Interactive CLI quick-setup\n  \
             hot-rs-launcher tui                         # Full-screen terminal UI",
        )
        // Global options
        .arg(arg!(-d --dir <DIR> "Game directory"))
        .arg(
            arg!(-t --threads <N> "Parallel download threads (assets scale to 2x, cap 64)")
                .value_parser(parse_threads)
                .default_value("16"),
        )
        .arg(arg!(-j --java <PATH> "Path to Java executable"))
        .arg(arg!(-v --version <VERSION> "Minecraft version").value_parser(parse_component))
        .arg(
            arg!(-l --loader <LOADER> "Mod loader filter (fabric, quilt, forge, neoforge)")
                .value_parser(["fabric", "quilt", "forge", "neoforge"]),
        )
        .arg(arg!(--"loader-version" <VERSION> "Specific loader version ID"))
        .arg(arg!(--"mod-version" <ID> "Modrinth version ID or CurseForge file ID"))
        .arg(
            arg!(-r --ram <RAM> "RAM allocation, 128M-64G (e.g. 4G, 2048M)")
                .value_parser(parse_ram)
                .default_value("4096"),
        )
        .arg(arg!(--width <PIXELS> "Game window width").value_parser(value_parser!(u32).range(1..)))
        .arg(
            arg!(--height <PIXELS> "Game window height")
                .value_parser(value_parser!(u32).range(1..)),
        )
        .arg(arg!(--fabric "Launch with Fabric loader").action(ArgAction::SetTrue))
        .arg(arg!(--quilt "Launch with Quilt loader").action(ArgAction::SetTrue))
        .arg(arg!(--forge "Launch with Forge loader").action(ArgAction::SetTrue))
        .arg(arg!(--neoforge "Launch with NeoForge loader").action(ArgAction::SetTrue))
        .arg(arg!(--"no-assets" "Skip asset downloads").action(ArgAction::SetTrue))
        .arg(
            arg!(--official "Force use official Mojang/Forge URLs (no mirror)")
                .action(ArgAction::SetTrue),
        )
        .arg(arg!(--bmcl "Use BMCLAPI where supported (大陆用户推荐)").action(ArgAction::SetTrue))
        .arg(
            arg!(--proxy <URL> "HTTP(S) proxy, e.g. http://127.0.0.1:7890 (also reads HTTPS_PROXY)"),
        )
        .arg(
            arg!(--"max-speed" <RATE> "Download speed cap (e.g. 5M, 500K, 0 for unlimited)")
                .value_parser(clap::builder::ValueParser::new(http::parse_speed_limit)),
        )
        .arg(
            arg!(--"no-chunked" "Disable segmented parallel Range downloads for large files")
                .action(ArgAction::SetTrue),
        )
        .arg(
            arg!(--mode <MODE> "TUI experience mode: guided, standard, expert")
                .value_parser(["guided", "standard", "expert"]),
        )
        .arg(
            arg!(--theme <THEME> "TUI color theme: emerald, catppuccin, tokyo, nord, classic")
                .value_parser(["emerald", "catppuccin", "tokyo", "nord", "classic"]),
        )
        .arg(arg!(--lang <LANG> "TUI and Microsoft setup language: English or simplified Chinese").value_parser(["en", "zh"]))
        .arg(arg!(--"no-splash" "Skip the TUI intro for this session").action(ArgAction::SetTrue))
        .arg(arg!(--"reduced-motion" "Reduce TUI animation and skip the intro").action(ArgAction::SetTrue))
        .arg(arg!(--reset "Clear selection (select), reset instance overrides (config) or local app ID (microsoft-client)").action(ArgAction::SetTrue))
        .arg(arg!(--notes <TEXT> "Optional note saved on the instance (config)"))
        .arg(arg!(--check "Validate Microsoft client settings offline").action(ArgAction::SetTrue))
        .arg(arg!(--"manual-callback" "Use a manually pasted nativeclient browser redirect instead of localhost").action(ArgAction::SetTrue))
        .arg(
            arg!(--limit <N> "Max search results")
                .value_parser(value_parser!(u32).range(1..=100))
                .default_value("10"),
        )
        .arg(
            arg!(--"java-major" <N> "Java major version for install-java (e.g. 8, 17, 21)")
                .value_parser(value_parser!(u32).range(8..=99)),
        )
        .arg(
            arg!(--"jvm-args" <ARGS> "Extra JVM arguments (quotes supported)")
                .allow_hyphen_values(true),
        )
        .arg(
            arg!(--gc <PRESET> "GC preset: auto, g1, zgc, parallel, serial, none")
                .value_parser(clap::builder::ValueParser::new(
                    crate::launcher::GcPreset::parse,
                ))
                .default_value("auto"),
        )
        .arg(arg!(--fullscreen "Start the game in fullscreen").action(ArgAction::SetTrue))
        .arg(
            arg!(--server <ADDR> "Join a server directly (host or host:port)")
                .value_parser(parse_server_arg),
        )
        .arg(
            arg!(--"dry-run" "Preview supported actions (play, remove-version, import, ...) without applying")
                .action(ArgAction::SetTrue),
        )
        .arg(
            arg!(--"no-diagnose" "Skip crash analysis after a failed launch")
                .action(ArgAction::SetTrue),
        )
        .arg(arg!(--apply "Apply available mod updates").action(ArgAction::SetTrue))
        .arg(arg!(--all "Include disabled mods when checking updates").action(ArgAction::SetTrue))
        .arg(arg!(-o --output <PATH> "Output file for export-modpack / backup-save / completions"))
        .arg(arg!(--name <NAME> "New instance id (rename/copy) or pack name (import)"))
        .arg(
            arg!(--"keep-saves" "Keep saves/ when removing an instance").action(ArgAction::SetTrue),
        )
        .arg(arg!(--"keep-mods" "Keep mods/ when removing an instance").action(ArgAction::SetTrue))
        .arg(arg!(--"with-mods" "Include mods/ in backups").action(ArgAction::SetTrue))
        .arg(
            arg!(--"install-loader" "Install the loader needed by an imported modpack or shader")
                .action(ArgAction::SetTrue),
        )
        .arg(arg!(--"cf-api-key" <KEY> "CurseForge API key (also reads MC_LAUNCHER_CF_API_KEY / CURSEFORGE_API_KEY)"))
        .arg(arg!(--"manual-dir" <DIR> "Folder of manually downloaded CurseForge mods to reuse during import"))
        .arg(
            arg!(--json "Machine-readable output on supported commands").action(ArgAction::SetTrue),
        )
        .arg(
            arg!(--yes "Confirm requested changes; required for instance removal. May accept Modrinth dependencies")
                .action(ArgAction::SetTrue),
        )
        .arg(
            arg!(--"no-deps" "Do not install or prompt for required mod dependencies")
                .action(ArgAction::SetTrue),
        )
        .arg(
            arg!(--page <N> "Search/browse page, 1-based")
                .value_parser(value_parser!(u32).range(1..=1000))
                .default_value("1"),
        )
        .arg(
            arg!(--sort <SORT> "Search sort: relevance, downloads, newest, updated")
                .value_parser(["relevance", "downloads", "newest", "updated"])
                .default_value("relevance"),
        )
        .arg(
            arg!(--category <CAT> "Modrinth category slug or numeric CurseForge category")
                .value_parser(parse_component),
        )
        .arg(arg!(--browse "Browse popular projects without a query").action(ArgAction::SetTrue))
        .arg(
            arg!(--deep "Re-hash cached files instead of only checking presence (repair)")
                .action(ArgAction::SetTrue),
        )
        .arg(
            arg!(--enable "Enable a downloaded resource pack or shader pack")
                .action(ArgAction::SetTrue),
        )
        .arg(
            arg!(--lines <N> "Number of log lines to display (logs)")
                .value_parser(value_parser!(u32).range(1..=5000))
                .default_value("80"),
        )
        .arg(arg!(--follow "Follow latest.log live as new lines are written (logs)").action(ArgAction::SetTrue))
        .arg(arg!(--errors "Show only warnings and errors (logs)").action(ArgAction::SetTrue))
        .arg(arg!(--crash "Inspect newest crash report instead of latest.log (logs)").action(ArgAction::SetTrue))
        .arg(arg!(--filter <TEXT> "Case-insensitive text filter (logs / options)"))
        .arg(
            arg!(--preset <PRESET> "Apply options.txt preset: performance, balanced, quality")
                .value_parser(["performance", "balanced", "quality"]),
        )
        .arg(arg!(--ping "Concurrently probe all listed servers via SLP (servers)").action(ArgAction::SetTrue))
        .arg(arg!(--detail "Inspect JAR metadata for installed mods (list-mods)").action(ArgAction::SetTrue))
        .arg(arg!(--install "Install the smart-recommended or chosen version from detail/project").action(ArgAction::SetTrue))
        .arg(arg!(-I --interactive "Interactively pick a search result to inspect details & choose a version (TTY)").action(ArgAction::SetTrue))
        .arg(
            arg!(--channel <CHANNEL> "Release channel filter in detail: all, release, beta")
                .value_parser(["all", "release", "beta"])
                .default_value("all"),
        )
        .arg(arg!(--revoke "Invalidate the external session before unbinding"))
        .arg(arg!(--"cf-kind" <KIND> "CurseForge category").value_parser(["mods","resourcepacks","shaders","modpacks"]))
        // Positional: action
        .arg(
            arg!([ACTION] "Action to perform")
                .default_value("play")
                .value_parser([
                    "cf-search","cf-detail",
                    "login-yggdrasil","logout-yggdrasil","install-injector",
                    "login",
                    "microsoft-client",
                    "offline",
                    "play",
                    "launch",
                    "download",
                    "logout",
                    "accounts",
                    "list-versions",
                    "list-loaders",
                    "list-installed",
                    "select",
                    "list-mods",
                    "search",
                    "search-more",
                    "detail",
                    "project",
                    "info",
                    "search-resourcepacks",
                    "search-shaders",
                    "search-datapacks",
                    "search-modpacks",
                    "download-resourcepack",
                    "download-shader",
                    "download-datapack",
                    "download-modpack",
                    "optimize-mods",
                    "install-fabric",
                    "install-quilt",
                    "install-forge",
                    "install-neoforge",
                    "install-mod",
                    "disable-mod",
                    "enable-mod",
                    "uninstall-mod",
                    "list-java",
                    "install-java",
                    "remove-version",
                    "delete-version",
                    "rename-version",
                    "copy-version",
                    "config",
                    "export-modpack",
                    "import-modpack",
                    "import",
                    "update-mods",
                    "diagnose",
                    "backup",
                    "list-backups",
                    "restore-backup",
                    "list-saves",
                    "backup-save",
                    "import-save",
                    "delete-save",
                    "list-resourcepacks",
                    "enable-resourcepack",
                    "disable-resourcepack",
                    "import-resourcepack",
                    "delete-resourcepack",
                    "list-shaders",
                    "enable-shader",
                    "disable-shader",
                    "import-shader",
                    "delete-shader",
                    "doctor",
                    "prune",
                    "repair",
                    "speedtest",
                    "ping",
                    "servers",
                    "add-server",
                    "remove-server",
                    "logs",
                    "options",
                    "stats",
                    "disk-usage",
                    "wizard",
                    "init",
                    "completions",
                    "tui",
                    "ui",
                ]),
        )
        // Positional: query & optional extra paths (for `import`)
        .arg(arg!([QUERY] "Offline name, public UUID (microsoft-client), server, asset path, search query / slug"))
        .arg(
            arg!([EXTRA]... "Additional asset paths to import (drag-and-drop multiple files)")
                .num_args(0..),
        )
        .arg(arg!(--"launcher-version" "Print launcher version").action(ArgAction::Version))
        .arg(
            arg!(--about "Show project, author and repository information")
                .action(ArgAction::SetTrue),
        )
        .arg(arg!(--verbose "Enable diagnostic logging").action(ArgAction::SetTrue))
        .group(
            clap::ArgGroup::new("loader-choice")
                .args(["loader", "fabric", "quilt", "forge", "neoforge"])
                .multiple(false),
        )
        .group(
            clap::ArgGroup::new("source-choice")
                .args(["official", "bmcl"])
                .multiple(false),
        )
}

/// Restore the default SIGPIPE behaviour so piping into head/tail exits
/// quietly instead of panicking on a closed stdout.
#[cfg(unix)]
fn reset_sigpipe() {
    extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
    }
    const SIGPIPE: i32 = 13;
    const SIG_DFL: usize = 0;
    unsafe {
        signal(SIGPIPE, SIG_DFL);
    }
}

#[cfg(not(unix))]
fn reset_sigpipe() {}

fn main() {
    reset_sigpipe();
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("__complete")) {
        let mut args = std::env::args_os()
            .skip(2)
            .map(|s| s.to_string_lossy().into_owned());
        if let Some(current) = args.next() {
            if let Some(prefix) = current.strip_prefix(':') {
                for candidate in completion::candidates(prefix, &args.collect::<Vec<_>>()) {
                    println!("{candidate}")
                }
            }
        }
        return;
    }
    let matches = build_cli().get_matches();
    if matches
        .get_one::<String>("ACTION")
        .is_some_and(|a| a == "completions")
    {
        let shell = matches
            .get_one::<String>("QUERY")
            .map(String::as_str)
            .unwrap_or_default();
        let Some(script) = completion::script(shell) else {
            crate::die!("Specify a shell: bash, zsh, fish, powershell or elvish.")
        };
        if let Some(path) = matches.get_one::<String>("output") {
            completion::save(script, std::path::Path::new(path))
                .unwrap_or_else(|err| crate::die!(format!("Cannot create {path}: {err}")));
            println!("Saved {path}");
        } else {
            print!("{script}");
        }
        return;
    }
    let structured_output = matches.get_flag("json");
    crate::log::set_quiet(structured_output);
    crate::log::set_verbose(!structured_output && matches.get_flag("verbose"));
    // Must happen before the lazily-built HTTP agent handles its first request.
    if let Some(proxy) = matches.get_one::<String>("proxy") {
        http::set_proxy(Some(proxy)).unwrap_or_else(|error| crate::die!(error));
    }
    if let Some(&speed) = matches.get_one::<u64>("max-speed") {
        http::set_max_speed(speed);
    }
    if matches.get_flag("no-chunked") {
        http::set_chunked_download(false);
    }
    if matches.get_flag("about") {
        print_about();
        return;
    }

    // Extract options
    let game_dir = PathBuf::from(
        matches
            .get_one::<String>("dir")
            .cloned()
            .unwrap_or_else(|| {
                crate::util::default_game_dir()
                    .to_string_lossy()
                    .to_string()
            }),
    );
    let game_dir = util::absolute_path(&game_dir).unwrap_or_else(|e| crate::die!(e));
    let threads = *matches.get_one::<usize>("threads").unwrap();
    let mut action = matches.get_one::<String>("ACTION").unwrap().clone();
    let query = matches.get_one::<String>("QUERY").cloned();
    let extra_queries: Vec<String> = matches
        .get_many::<String>("EXTRA")
        .map(|vals| vals.cloned().collect())
        .unwrap_or_default();
    let mc_version = matches.get_one::<String>("version").cloned();
    let loader_arg = matches.get_one::<String>("loader").cloned();
    let loader_version = matches.get_one::<String>("loader-version").cloned();
    let mod_version = matches.get_one::<String>("mod-version").cloned();
    let ram_mb = *matches.get_one::<u32>("ram").unwrap();
    let java_path = matches.get_one::<String>("java").cloned();
    let width = matches.get_one::<u32>("width").copied();
    let height = matches.get_one::<u32>("height").copied();
    let no_assets = matches.get_flag("no-assets");
    let manual_callback = matches.get_flag("manual-callback");
    let official_flag = matches.get_flag("official");
    let bmcl_flag = matches.get_flag("bmcl");
    let fabric_flag = matches.get_flag("fabric");
    let quilt_flag = matches.get_flag("quilt");
    let forge_flag = matches.get_flag("forge");
    let neoforge_flag = matches.get_flag("neoforge");
    let reset_flag = matches.get_flag("reset");
    let notes_arg = matches.get_one::<String>("notes").cloned();
    let ux_mode_arg = matches.get_one::<String>("mode").cloned();
    let theme_arg = matches.get_one::<String>("theme").cloned();
    let no_chunked = matches.get_flag("no-chunked");
    let max_speed_arg = matches.get_one::<u64>("max-speed").copied();
    let limit = *matches.get_one::<u32>("limit").unwrap();
    let java_major = matches.get_one::<u32>("java-major").copied();
    let jvm_args = match matches.get_one::<String>("jvm-args") {
        Some(value) => split_args(value).unwrap_or_else(|e| crate::die!(e)),
        None => Vec::new(),
    };
    let gc = matches
        .get_one::<crate::launcher::GcPreset>("gc")
        .copied()
        .unwrap_or_default();
    let fullscreen = matches.get_flag("fullscreen");
    let server = matches.get_one::<String>("server").cloned();
    let dry_run = matches.get_flag("dry-run");
    let diagnose = !matches.get_flag("no-diagnose");
    let apply_updates = matches.get_flag("apply");
    let include_disabled = matches.get_flag("all");
    let output = matches
        .get_one::<String>("output")
        .cloned()
        .map(PathBuf::from);
    let new_name = matches.get_one::<String>("name").cloned();
    let keep_saves = matches.get_flag("keep-saves");
    let keep_mods = matches.get_flag("keep-mods");
    let with_mods = matches.get_flag("with-mods");
    let install_loader = matches.get_flag("install-loader");
    let cf_api_key = matches.get_one::<String>("cf-api-key").cloned();
    let manual_dir = matches
        .get_one::<String>("manual-dir")
        .cloned()
        .map(PathBuf::from);
    let json_output = matches.get_flag("json");
    let assume_yes = matches.get_flag("yes");
    let no_deps = matches.get_flag("no-deps");
    let page = *matches.get_one::<u32>("page").unwrap();
    let sort = matches
        .get_one::<String>("sort")
        .cloned()
        .unwrap_or_else(|| "relevance".into());
    let category = matches.get_one::<String>("category").cloned();
    let browse = matches.get_flag("browse");
    let enable_pack = matches.get_flag("enable");
    let deep = matches.get_flag("deep");
    let log_lines = *matches.get_one::<u32>("lines").unwrap() as usize;
    let follow_logs = matches.get_flag("follow");
    let errors_only = matches.get_flag("errors");
    let crash_log = matches.get_flag("crash");
    let text_filter = matches.get_one::<String>("filter").cloned();
    let options_preset = matches.get_one::<String>("preset").cloned();
    let ping_servers_flag = matches.get_flag("ping");
    let mod_detail_flag = matches.get_flag("detail");
    let detail_install_flag = matches.get_flag("install");
    let interactive_search_flag = matches.get_flag("interactive");
    let detail_channel = matches
        .get_one::<String>("channel")
        .cloned()
        .unwrap_or_else(|| "all".into());

    let setup_lang = matches
        .get_one::<String>("lang")
        .map(|s| tui::i18n::Lang::from_code(s));
    if action == "select" {
        selection::run(&game_dir, &matches).unwrap_or_else(|e| crate::die!(e));
        return;
    }
    let mc_version = if mc_version.is_none() && selection::uses_active(&action, query.is_some()) {
        selection::active(&game_dir).unwrap_or_else(|e| crate::die!(e))
    } else {
        mc_version
    };
    if action == "microsoft-client" {
        if !extra_queries.is_empty()
            || dry_run
            || manual_callback
            || matches.get_flag("check")
            || matches.get_flag("revoke")
            || reset_flag && query.is_some()
            || assume_yes && query.is_none()
        {
            crate::die!("Use microsoft-client [CLIENT_UUID [--yes] | --reset] [--dir PATH] [--json]. No login is started.")
        }
        ms_setup::configure(
            &game_dir,
            query.as_deref(),
            reset_flag,
            assume_yes,
            json_output,
            setup_lang.unwrap_or_default(),
        );
        return;
    }
    if matches!(action.as_str(), "cf-search" | "cf-detail") {
        if !extra_queries.is_empty()
            || dry_run
            || matches.get_flag("check")
            || matches.get_flag("revoke")
        {
            crate::die!("Use one quoted search term or project ID. For a preview use cf-detail without --install.")
        }
        curseforge::run(&matches, &game_dir, mc_version.as_deref())
            .unwrap_or_else(|e| crate::die!(e));
        return;
    }
    if matches.get_flag("revoke") && action != "logout-yggdrasil" {
        crate::die!("--revoke only applies to logout-yggdrasil")
    }
    if matches!(
        action.as_str(),
        "login-yggdrasil" | "logout-yggdrasil" | "install-injector"
    ) {
        if !extra_queries.is_empty()
            || action != "login-yggdrasil" && query.is_some()
            || json_output
            || dry_run
            || matches.get_flag("check")
        {
            crate::die!("Use an explicit instance (-v) and no extra arguments. These actions are not available in preview or JSON mode.")
        }
        if action == "install-injector" {
            let path = yggdrasil::injector(&game_dir, false).unwrap_or_else(|e| crate::die!(e));
            println!(
                "Verified {} · SHA-256 {}",
                path.display(),
                yggdrasil::SHA256
            );
            return;
        }
        let id = mc_version
            .as_deref()
            .unwrap_or_else(|| crate::die!("Specify the target instance with -v."));
        let result = if action == "login-yggdrasil" {
            yggdrasil::login(&game_dir, id, query.as_deref())
        } else {
            yggdrasil::logout(&game_dir, id, matches.get_flag("revoke"))
        };
        println!("{}", result.unwrap_or_else(|e| crate::die!(e)));
        return;
    }
    if action == "accounts" && json_output {
        println!(
            "{}",
            account::AccountManager::public_metadata(&game_dir).unwrap_or_else(|e| crate::die!(e))
        );
        return;
    }
    if matches.get_flag("check") {
        if action != "login" {
            crate::die!("--check applies to login only")
        }
        let report = auth::preflight(&game_dir, manual_callback);
        if json_output {
            println!("{report}")
        } else if setup_lang == Some(tui::i18n::Lang::Chinese) {
            let client = auth::client::Client::load(&game_dir);
            if client.valid() {
                println!(
                    "Microsoft · {}。仅检查 UUID 格式，不代表授权或登录成功。",
                    ms_setup::status(&client, tui::i18n::Lang::Chinese)
                );
            } else {
                ms_setup::print_guide(&client, tui::i18n::Lang::Chinese);
            }
        } else {
            println!(
                "Microsoft · offline check only: {}",
                report["hint"].as_str().unwrap_or_default()
            )
        }
        if report["client_id_format_valid"] != true {
            std::process::exit(1)
        }
        return;
    }
    if action == "login" && json_output {
        crate::die!(
            "Run login --check --json for a local check. Interactive login does not emit JSON."
        )
    }
    if action == "login" {
        let client = auth::client::Client::load(&game_dir);
        if !client.valid() {
            ms_setup::print_guide(&client, setup_lang.unwrap_or_default());
            crate::die!(client.hint())
        }
    }
    if matches!(action.as_str(), "remove-version" | "delete-version") {
        if query.is_some() && mc_version.is_some() && query != mc_version
            || !extra_queries.is_empty()
        {
            crate::die!("Specify one unambiguous instance ID.")
        }
        let id = instance_arg(&query, &mc_version);
        if !dry_run && !assume_yes {
            crate::die!(
                "Refusing to remove an instance without --yes.",
                "Preview with --dry-run. Add --keep-saves or --keep-mods if needed."
            )
        }
        cmd_remove_version(&game_dir, &id, keep_saves, keep_mods, dry_run, json_output);
        return;
    }
    // Resolve source mode: manual > auto-detect
    let manual_mode = if official_flag && bmcl_flag {
        crate::die!("Cannot use both --official and --bmcl.");
    } else if official_flag {
        Some(SourceMode::Official)
    } else if bmcl_flag {
        Some(SourceMode::BmclApi)
    } else {
        None
    };

    let resolved_mode = http::resolve_source_mode(manual_mode);
    http::set_source_mode(resolved_mode);
    let mode_label = match resolved_mode {
        SourceMode::Official => "official",
        SourceMode::BmclApi => "BMCLAPI mirror",
        _ => "auto",
    };
    crate::debug_msg!("Download source: {}", mode_label);

    // Normalize alias
    if action == "launch" {
        action = "play".to_string();
    }
    if action == "ui" {
        action = "tui".to_string();
    }
    if action == "tui" && !tui::terminal_available() {
        crate::die!(
            "The TUI needs an interactive terminal with ANSI support.",
            "  Run it from a normal terminal (not TERM=dumb), or use 'hot-rs-launcher play' / '--help'."
        );
    }

    // Resolve loader from flags
    let loader = resolve_loader(
        loader_arg,
        fabric_flag,
        quilt_flag,
        forge_flag,
        neoforge_flag,
    );

    if no_assets && action != "download" {
        crate::die!("--no-assets is only supported for the download action.");
    }
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build_global()
        .unwrap_or_else(|e| crate::die!(format!("Cannot initialize download workers: {e}")));
    let mut launcher =
        MinecraftLauncher::new(&game_dir, threads).unwrap_or_else(|e| crate::die!(e));
    if let Some(ref j) = java_path {
        launcher.set_java(j).unwrap_or_else(|e| crate::die!(e));
    }

    // --- Dispatch ---
    match action.as_str() {
        "logout" => cmd_logout(&mut launcher),
        "accounts" => cmd_accounts(&launcher),
        "list-versions" => cmd_list_versions(json_output),
        "list-loaders" => cmd_list_loaders(),
        "list-installed" => cmd_list_installed(&game_dir, &launcher, json_output),
        "list-mods" => cmd_list_mods(&game_dir, mc_version, mod_detail_flag, json_output),
        "search" => cmd_search(
            &game_dir,
            query,
            limit,
            mc_version,
            loader.as_deref(),
            page,
            sort.clone(),
            category.clone(),
            browse,
            interactive_search_flag,
            assume_yes,
            no_deps,
            enable_pack,
            install_loader,
            json_output,
        ),
        "search-resourcepacks" | "search-shaders" | "search-datapacks" | "search-modpacks" => {
            let kind = match action.as_str() {
                "search-shaders" => crate::discover::DiscoverKind::Shaders,
                "search-datapacks" => crate::discover::DiscoverKind::DataPacks,
                "search-modpacks" => crate::discover::DiscoverKind::Modpacks,
                _ => crate::discover::DiscoverKind::ResourcePacks,
            };
            cmd_search_kind(
                &game_dir,
                kind,
                query,
                limit,
                mc_version,
                if kind == crate::discover::DiscoverKind::Modpacks {
                    loader.as_deref()
                } else {
                    None
                },
                page,
                sort.clone(),
                category.clone(),
                browse,
                interactive_search_flag,
                assume_yes,
                no_deps,
                enable_pack,
                install_loader,
                json_output,
            );
        }
        "download-resourcepack" => {
            let slug = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the Modrinth project slug.",
                    "Example: hot-rs-launcher download-resourcepack stay-true -v 1.21.4"
                )
            });
            cmd_download_resourcepack(
                &game_dir,
                mc_version.clone(),
                &slug,
                mod_version.as_deref(),
                enable_pack,
            );
        }
        "download-shader" => {
            let slug = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the Modrinth project slug.",
                    "Example: hot-rs-launcher download-shader complementary-reimagined -v 1.21.4"
                )
            });
            cmd_download_shader(
                &game_dir,
                mc_version.clone(),
                &slug,
                mod_version.as_deref(),
                enable_pack,
                install_loader,
            );
        }
        "download-datapack" => {
            let slug = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the Modrinth project slug.",
                    "Example: hot-rs-launcher download-datapack terralith -v 1.21.4"
                )
            });
            cmd_download_datapack(&game_dir, mc_version.clone(), &slug, mod_version.as_deref());
        }
        "download-modpack" => {
            let slug = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the Modrinth modpack slug.",
                    "Example: hot-rs-launcher download-modpack fabulously-optimized"
                )
            });
            cmd_download_modpack(
                &game_dir,
                &slug,
                mod_version.as_deref(),
                new_name.as_deref(),
                install_loader,
                java_path.as_deref(),
            );
        }
        "optimize-mods" => cmd_optimize_mods(
            &game_dir,
            mc_version.clone(),
            loader.clone(),
            limit,
            apply_updates,
            assume_yes,
            json_output,
        ),
        "search-more" | "detail" | "project" | "info" => cmd_project_detail(
            &game_dir,
            query,
            mc_version,
            loader.as_deref(),
            text_filter.as_deref(),
            &detail_channel,
            include_disabled,
            limit as usize,
            detail_install_flag || interactive_search_flag,
            mod_version.as_deref(),
            assume_yes,
            no_deps,
            enable_pack,
            install_loader,
            java_path.as_deref(),
            json_output,
        ),
        "install-fabric" => cmd_install_fabric(&game_dir, mc_version, loader_version.as_deref()),
        "install-quilt" => cmd_install_quilt(&game_dir, mc_version, loader_version.as_deref()),
        "install-forge" => cmd_install_forge(
            &game_dir,
            mc_version,
            loader_version.as_deref(),
            java_path.as_deref(),
        ),
        "install-neoforge" => cmd_install_neoforge(
            &game_dir,
            mc_version,
            loader_version.as_deref(),
            java_path.as_deref(),
        ),
        "install-mod" => cmd_install_mod(
            &game_dir,
            query,
            mc_version,
            loader.as_deref(),
            mod_version.as_deref(),
            if no_deps {
                DependencyMode::Skip
            } else if assume_yes {
                DependencyMode::Auto
            } else {
                DependencyMode::Ask
            },
        ),
        "disable-mod" => cmd_disable_mod(&game_dir, query, mc_version, include_disabled),
        "enable-mod" => cmd_enable_mod(&game_dir, query, mc_version, include_disabled),
        "uninstall-mod" => cmd_uninstall_mod(&game_dir, query, mc_version),
        "login" => cmd_login(&mut launcher, manual_callback),
        "offline" => cmd_offline(&mut launcher, query.as_deref().unwrap_or("Steve")),
        "download" => cmd_download(&mut launcher, mc_version.as_deref(), no_assets),
        "list-java" => cmd_list_java(&game_dir, mc_version.clone(), json_output),
        "install-java" => cmd_install_java(&game_dir, java_major, threads),
        "rename-version" => {
            let from = instance_arg(&query, &mc_version);
            let to = new_name.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the new instance id with --name.",
                    "Example: hot-rs-launcher rename-version -v 1.21.4 --name my-pack"
                )
            });
            cmd_rename_version(&game_dir, &from, &to);
        }
        "copy-version" => {
            let from = instance_arg(&query, &mc_version);
            let to = new_name.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the new instance id with --name.",
                    "Example: hot-rs-launcher copy-version -v 1.21.4 --name 1.21.4-b"
                )
            });
            cmd_copy_version(&game_dir, &from, &to);
        }
        "config" => {
            let id = instance_arg(&query, &mc_version);
            let explicit_ram = matches.value_source("ram") == Some(ValueSource::CommandLine);
            let explicit_gc = matches.value_source("gc") == Some(ValueSource::CommandLine);
            let explicit_java = matches.value_source("java") == Some(ValueSource::CommandLine);
            let explicit_jvm = matches.value_source("jvm-args") == Some(ValueSource::CommandLine);
            let explicit_width = matches.value_source("width") == Some(ValueSource::CommandLine);
            let explicit_height = matches.value_source("height") == Some(ValueSource::CommandLine);
            let explicit_full =
                matches.value_source("fullscreen") == Some(ValueSource::CommandLine);
            let explicit_server = matches.value_source("server") == Some(ValueSource::CommandLine);
            cmd_instance_config(
                &game_dir,
                &id,
                InstanceConfigPatch {
                    reset: reset_flag,
                    ram_mb: explicit_ram.then_some(ram_mb),
                    java: explicit_java.then(|| java_path.clone().unwrap_or_default()),
                    gc: explicit_gc.then(|| gc.label().to_string()),
                    jvm_args: explicit_jvm.then(|| {
                        matches
                            .get_one::<String>("jvm-args")
                            .cloned()
                            .unwrap_or_default()
                    }),
                    width: if explicit_width { width } else { None },
                    height: if explicit_height { height } else { None },
                    fullscreen: explicit_full.then_some(fullscreen),
                    server: if explicit_server {
                        server.clone()
                    } else {
                        None
                    },
                    notes: notes_arg.clone(),
                },
                json_output,
            );
        }
        "export-modpack" => {
            let id = instance_arg(&query, &mc_version);
            cmd_export_modpack(&game_dir, &id, loader.as_deref(), output.clone());
        }
        "import-modpack" => {
            let raw = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the .mrpack or .zip modpack file to import.",
                    "Example: hot-rs-launcher import-modpack ./pack.zip"
                )
            });
            let cleaned = asset_import::unwrap_single_dropped_path(&raw).unwrap_or(raw);
            cmd_import_modpack(
                &game_dir,
                std::path::Path::new(&cleaned),
                new_name.as_deref(),
                install_loader,
                java_path.as_deref(),
                cf_api_key.clone(),
                manual_dir.clone(),
                threads,
                json_output,
            );
        }
        "import" => {
            let mut raw_inputs = Vec::new();
            if let Some(first) = query.clone() {
                raw_inputs.push(first);
            }
            raw_inputs.extend(extra_queries.iter().cloned());
            if raw_inputs.is_empty() {
                crate::die!(
                    "Provide one or more file/folder paths to import (supports drag-and-drop).",
                    "Example: hot-rs-launcher import ./BMC4.zip ./sodium.jar -v 1.20.1"
                );
            }
            cmd_import(
                &game_dir,
                &raw_inputs,
                asset_import::AssetImportOptions {
                    instance: mc_version.clone(),
                    name: new_name.clone(),
                    install_loader,
                    enable: enable_pack,
                    java: java_path.clone(),
                    cf_api_key: cf_api_key.clone(),
                    manual_dir: manual_dir.clone(),
                    threads,
                },
                dry_run,
                json_output,
            );
        }
        "update-mods" => cmd_update_mods(
            &game_dir,
            mc_version.clone(),
            loader.clone(),
            apply_updates,
            include_disabled,
        ),
        "diagnose" => cmd_diagnose(
            &game_dir,
            query.clone().or_else(|| mc_version.clone()),
            json_output,
        ),
        "backup" => {
            let id = instance_arg(&query, &mc_version);
            cmd_backup(&game_dir, &id, with_mods);
        }
        "list-backups" => cmd_list_backups(&game_dir, json_output),
        "restore-backup" => {
            let archive = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the backup archive to restore.",
                    "Example: hot-rs-launcher restore-backup ./backups/1.21.4-20240101-120000.zip"
                )
            });
            cmd_restore_backup(
                &game_dir,
                std::path::Path::new(&archive),
                mc_version.as_deref(),
            );
        }
        "list-saves" => cmd_list_saves(&game_dir, mc_version.clone(), json_output),
        "backup-save" => {
            let folder = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the world folder to back up.",
                    "Example: hot-rs-launcher backup-save 'My World' -v 1.21.4"
                )
            });
            cmd_backup_save(&game_dir, mc_version.clone(), &folder, output.clone());
        }
        "import-save" => {
            let archive = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the world archive to import.",
                    "Example: hot-rs-launcher import-save ./MyWorld.zip -v 1.21.4"
                )
            });
            cmd_import_save(
                &game_dir,
                mc_version.clone(),
                std::path::Path::new(&archive),
                new_name.as_deref(),
            );
        }
        "delete-save" => {
            let folder = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the world folder to delete.",
                    "Example: hot-rs-launcher delete-save 'My World' -v 1.21.4 --yes"
                )
            });
            if !assume_yes {
                crate::die!(
                    "Refusing to delete a world without --yes.",
                    "Re-run with --yes after checking the folder name."
                );
            }
            cmd_delete_save(&game_dir, mc_version.clone(), &folder);
        }
        "list-resourcepacks" => cmd_list_resourcepacks(&game_dir, mc_version.clone(), json_output),
        "enable-resourcepack" | "disable-resourcepack" => {
            let file = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the resource pack file name.",
                    "Example: hot-rs-launcher enable-resourcepack MyPack.zip -v 1.21.4"
                )
            });
            cmd_set_resourcepack(
                &game_dir,
                mc_version.clone(),
                &file,
                action == "enable-resourcepack",
            );
        }
        "import-resourcepack" => {
            let source = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the resource pack zip or folder to import.",
                    "Example: hot-rs-launcher import-resourcepack ./MyPack.zip -v 1.21.4"
                )
            });
            cmd_import_resourcepack(&game_dir, mc_version.clone(), std::path::Path::new(&source));
        }
        "delete-resourcepack" => {
            let file = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the resource pack file name to delete.",
                    "Example: hot-rs-launcher delete-resourcepack MyPack.zip -v 1.21.4 --yes"
                )
            });
            if !assume_yes {
                crate::die!(
                    "Refusing to delete a resource pack without --yes.",
                    "Re-run with --yes after checking the file name."
                );
            }
            cmd_delete_resourcepack(&game_dir, mc_version.clone(), &file);
        }
        "list-shaders" => cmd_list_shaders(&game_dir, mc_version.clone(), json_output),
        "enable-shader" => {
            let file = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the shader pack file name.",
                    "Example: hot-rs-launcher enable-shader ComplementaryShaders.zip -v 1.21.4"
                )
            });
            cmd_set_shader(&game_dir, mc_version.clone(), Some(&file), true);
        }
        "disable-shader" => {
            cmd_set_shader(&game_dir, mc_version.clone(), None, false);
        }
        "import-shader" => {
            let source = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the shader pack zip or folder to import.",
                    "Example: hot-rs-launcher import-shader ./Complementary.zip -v 1.21.4"
                )
            });
            cmd_import_shader(&game_dir, mc_version.clone(), std::path::Path::new(&source));
        }
        "delete-shader" => {
            let file = query.clone().unwrap_or_else(|| {
                crate::die!(
                    "Provide the shader pack file name to delete.",
                    "Example: hot-rs-launcher delete-shader Complementary.zip -v 1.21.4 --yes"
                )
            });
            if !assume_yes {
                crate::die!(
                    "Refusing to delete a shader pack without --yes.",
                    "Re-run with --yes after checking the file name."
                );
            }
            cmd_delete_shader(&game_dir, mc_version.clone(), &file);
        }
        "play" => {
            // Merge per-instance overrides from versions/<id>/instance.json for
            // any launch flag that wasn't explicitly set on the command line.
            let mut eff_ram = ram_mb;
            let mut eff_width = width;
            let mut eff_height = height;
            let mut eff_jvm = jvm_args.clone();
            let mut eff_gc = gc;
            let mut eff_fullscreen = fullscreen;
            let mut eff_server = server.clone();
            let mut eff_loader = loader.clone();

            let effective_target = mc_version.clone().or_else(|| {
                ModManager::list_installed_versions(&game_dir)
                    .last()
                    .cloned()
            });
            if let Some(ref target_id) = effective_target {
                if let Some(marker) = crate::instance::marker_for(&game_dir, target_id) {
                    if matches.value_source("ram") != Some(ValueSource::CommandLine) {
                        if let Some(m_ram) = marker.ram_mb {
                            eff_ram = m_ram;
                        }
                    }
                    if matches.value_source("java") != Some(ValueSource::CommandLine) {
                        if let Some(ref m_java) = marker.java {
                            launcher.set_java(m_java).unwrap_or_else(|e| crate::die!(e));
                        }
                    }
                    if matches.value_source("gc") != Some(ValueSource::CommandLine) {
                        if let Some(ref m_gc) = marker.gc {
                            if let Ok(parsed) = crate::launcher::GcPreset::parse(m_gc) {
                                eff_gc = parsed;
                            }
                        }
                    }
                    if matches.value_source("jvm-args") != Some(ValueSource::CommandLine) {
                        if let Some(ref m_jvm) = marker.jvm_args {
                            if let Ok(parsed) = split_args(m_jvm) {
                                eff_jvm = parsed;
                            }
                        }
                    }
                    if matches.value_source("width") != Some(ValueSource::CommandLine) {
                        eff_width = marker.width.or(eff_width);
                    }
                    if matches.value_source("height") != Some(ValueSource::CommandLine) {
                        eff_height = marker.height.or(eff_height);
                    }
                    if matches.value_source("fullscreen") != Some(ValueSource::CommandLine) {
                        if let Some(m_full) = marker.fullscreen {
                            eff_fullscreen = m_full;
                        }
                    }
                    if matches.value_source("server") != Some(ValueSource::CommandLine) {
                        eff_server = marker.server.or(eff_server);
                    }
                    if eff_loader.is_none() {
                        eff_loader = marker.loader;
                    }
                }
            }

            let options = crate::launcher::LaunchOptions {
                version: effective_target,
                ram_mb: eff_ram,
                loader: eff_loader,
                width: eff_width,
                height: eff_height,
                extra_jvm: eff_jvm,
                gc: eff_gc,
                fullscreen: eff_fullscreen,
                server: eff_server,
                dry_run,
                diagnose,
            };
            cmd_play(&mut launcher, options);
        }
        "doctor" => cmd_doctor(&game_dir, json_output),
        "prune" => cmd_prune(&game_dir, json_output, assume_yes),
        "repair" => cmd_repair(&mut launcher, &game_dir, json_output, deep, assume_yes),
        "speedtest" => cmd_speedtest(json_output),
        "ping" => cmd_ping(query.as_deref(), json_output),
        "servers" => cmd_servers(
            &game_dir,
            mc_version.clone(),
            ping_servers_flag,
            json_output,
        ),
        "add-server" => cmd_add_server(
            &game_dir,
            query.as_deref(),
            new_name.as_deref(),
            json_output,
        ),
        "remove-server" => cmd_remove_server(&game_dir, query.as_deref(), json_output),
        "logs" => cmd_logs(
            &game_dir,
            mc_version.clone(),
            log_lines,
            errors_only,
            text_filter.as_deref(),
            crash_log,
            follow_logs,
            json_output,
        ),
        "options" => {
            let mut raw_pairs = Vec::new();
            if let Some(first) = query.clone() {
                raw_pairs.push(first);
            }
            raw_pairs.extend(extra_queries.iter().cloned());
            cmd_options(
                &game_dir,
                mc_version.clone(),
                &raw_pairs,
                options_preset.as_deref(),
                text_filter.as_deref(),
                json_output,
            );
        }
        "stats" | "disk-usage" => cmd_stats(&game_dir, json_output),
        "wizard" | "init" => cmd_wizard(&mut launcher, &game_dir, setup_lang),

        "tui" => {
            let explicit_ram = matches.value_source("ram") == Some(ValueSource::CommandLine);
            let explicit_threads =
                matches.value_source("threads") == Some(ValueSource::CommandLine);
            let explicit_java = matches.value_source("java") == Some(ValueSource::CommandLine);
            let explicit_width = matches.value_source("width") == Some(ValueSource::CommandLine);
            let explicit_height = matches.value_source("height") == Some(ValueSource::CommandLine);
            let bootstrap = tui::app::Bootstrap {
                ram: explicit_ram.then_some(ram_mb),
                threads: explicit_threads.then_some(threads),
                java: explicit_java.then(|| java_path.clone().unwrap_or_default()),
                width: if explicit_width { width } else { None },
                height: if explicit_height { height } else { None },
                version: if matches.value_source("version") == Some(ValueSource::CommandLine) {
                    mc_version
                } else {
                    None
                },
                source: manual_mode,
                ux_mode: ux_mode_arg,
                theme: theme_arg,
                max_speed: max_speed_arg,
                chunked: no_chunked.then_some(false),
                no_splash: matches.get_flag("no-splash"),
                language: matches.get_one::<String>("lang").cloned(),
                reduced_motion: matches.get_flag("reduced-motion"),
            };
            tui::run(launcher, bootstrap)
                .unwrap_or_else(|e| crate::die!(format!("TUI error: {e}")));
        }
        _ => {
            eprintln!("Unknown action: {}", action);
            std::process::exit(1);
        }
    }
}

fn resolve_loader(
    loader_arg: Option<String>,
    fabric: bool,
    quilt: bool,
    forge: bool,
    neoforge: bool,
) -> Option<String> {
    if forge && neoforge {
        crate::die!("Cannot use both --forge and --neoforge.");
    }
    if let Some(l) = loader_arg {
        return Some(l);
    }
    if neoforge {
        return Some("neoforge".into());
    }
    if forge {
        return Some("forge".into());
    }
    if quilt {
        return Some("quilt".into());
    }
    if fabric {
        return Some("fabric".into());
    }
    None
}

// ─── command implementations ──────────────────────────────────────

fn cmd_logout(launcher: &mut MinecraftLauncher) {
    launcher.accounts.clear().unwrap_or_else(|e| crate::die!(e));
    println!("  Cleared all saved accounts.");
}

fn cmd_accounts(launcher: &MinecraftLauncher) {
    crate::log::header("Saved Accounts");
    let accs = launcher.accounts.accounts();
    if accs.as_object().is_none_or(|o| o.is_empty()) {
        crate::warn_msg!("No accounts saved.");
        crate::info!("Login:  hot-rs-launcher login");
        crate::info!("Offline: hot-rs-launcher offline <username>");
        return;
    }

    let default_key = launcher.accounts.default_key();
    for (key, acc) in accs.as_object().unwrap() {
        let is_default = if Some(key) == default_key.as_ref() {
            " (default)"
        } else {
            ""
        };
        let acc_type = acc["type"].as_str().unwrap_or("?");
        let username = acc["username"].as_str().unwrap_or("?");
        println!("  [{}] {}{}", acc_type, username, is_default);
        if acc_type == "yggdrasil" {
            println!("      {} · {}", acc["instance"], acc["provider"]);
        }

        if acc_type == "msa" {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs_f64();
            let expires = acc["expires_at"].as_f64().unwrap_or(0.0);
            if now > expires {
                println!("         Session expired -- will auto-refresh on next launch");
            } else {
                let remaining = expires - now;
                let hours = (remaining / 3600.0) as u32;
                println!("         Session valid (~{}h remaining)", hours);
            }
        }
    }
}

fn cmd_list_versions(json: bool) {
    let versions = mr::list_game_versions();
    let mut arr: Vec<_> = versions.as_array().cloned().unwrap_or_default();
    arr.sort_by(|a, b| {
        b["date"]
            .as_str()
            .unwrap_or("")
            .cmp(a["date"].as_str().unwrap_or(""))
    });
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "total": arr.len(),
                "versions": arr,
            }))
            .unwrap_or_default()
        );
        return;
    }
    crate::log::header("Minecraft Versions (from Modrinth)");

    for v in &arr {
        let marker = if v["major"].as_bool().unwrap_or(false) {
            " *"
        } else {
            ""
        };
        println!(
            "  {: <12} {: <10} {}{}",
            v["version"].as_str().unwrap_or("?"),
            v["version_type"].as_str().unwrap_or("?"),
            v["date"]
                .as_str()
                .unwrap_or("?")
                .chars()
                .take(10)
                .collect::<String>(),
            marker
        );
    }
    crate::info!("Total: {} versions", arr.len());
}

fn cmd_list_loaders() {
    crate::log::header("Mod Loaders");
    let loaders = mr::list_loaders();
    println!("  Modrinth loaders:");
    for l in &loaders {
        println!("  - {}", l);
    }
    println!("  Built-in loaders:");
    for l in &["fabric", "quilt", "forge", "neoforge"] {
        println!("  - {}", l);
    }
    crate::info!(
        "Total: {} loaders from Modrinth + built-in loaders",
        loaders.len()
    );
}

fn cmd_list_installed(game_dir: &std::path::Path, launcher: &MinecraftLauncher, json: bool) {
    let active = selection::saved(game_dir).ok().flatten();
    let instances = InstanceManager::new(game_dir).list();
    // Read account metadata without touching the OS keychain: listing must not
    // trigger a keychain prompt or a slow D-Bus round trip.
    let account = launcher.accounts.default_key().and_then(|key| {
        launcher
            .accounts
            .accounts()
            .get(&key)
            .map(|value| (key, value))
    });
    if json {
        let account = account
            .as_ref()
            .map(|(key, value)| {
                serde_json::json!({
                    "key": key,
                    "username": value["username"],
                    "type": value["type"],
                })
            })
            .unwrap_or(serde_json::Value::Null);
        let value = serde_json::json!({
            "account": account,
            "active_version":active,
            "total": instances.len(),
            "instances": instances.iter().map(|detail| serde_json::json!({
                "id": detail.id,
                "base": detail.base,
                "name": detail.name,
                "java_major": detail.java_major,
                "loaders": detail.loaders,
                "jar_size": detail.jar_size,
                "total_size": detail.total_size,
                "saves_size": detail.saves_size,
                "mods_enabled": detail.mods_enabled,
                "mods_disabled": detail.mods_disabled,
                "play_time_secs": detail.play_time_secs,
                "launch_count": detail.launch_count,
                "has_overrides": detail.has_overrides,
                "last_played": detail.last_played.and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map(|age| age.as_secs()),
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    crate::log::header("Locally Installed Minecraft Versions");
    if instances.is_empty() {
        crate::warn_msg!("No versions installed.");
        crate::info!("Download one: hot-rs-launcher download -v <version>");
        return;
    }

    for detail in &instances {
        let loaders = if detail.loaders.is_empty() {
            "vanilla".to_string()
        } else {
            detail.loaders.join("+")
        };
        let mut tags = vec![format!(
            "{:<8} {:<16}",
            detail
                .java_major
                .map(|major| format!("Java {major}"))
                .unwrap_or_else(|| "Java ?".into()),
            loaders
        )];
        if active.as_ref() == Some(&detail.id) {
            tags.push("[active]".into());
        }
        let mods = detail.mods_enabled + detail.mods_disabled;
        if mods > 0 {
            tags.push(format!("{mods} mod(s)"));
        }
        if detail.base != detail.id {
            tags.push(format!("base {}", detail.base));
        }
        if let Some(name) = detail.name.as_deref() {
            if name != detail.id && name != detail.base {
                tags.push(format!("\"{name}\""));
            }
        }
        if detail.has_overrides {
            tags.push("[custom]".into());
        }
        if detail.play_time_secs > 0 {
            tags.push(format!(
                "played {}",
                crate::tui::theme::format_duration(std::time::Duration::from_secs(
                    detail.play_time_secs
                ))
            ));
        }
        println!(
            "  {:<28} {:>9}  {}",
            detail.id,
            format_size(detail.total_size),
            tags.join("  ")
        );
    }

    println!("\n  Total: {} instance(s)", instances.len());
    if let Some((_, acc)) = &account {
        println!(
            "  Account: {} ({})",
            acc["username"].as_str().unwrap_or("?"),
            acc["type"].as_str().unwrap_or("?")
        );
    } else {
        println!("  No account saved. Run: hot-rs-launcher login");
    }
}

fn cmd_list_mods(game_dir: &std::path::Path, mc_version: Option<String>, detail: bool, json: bool) {
    let mc_version = resolve_mc_version_quiet(mc_version, game_dir, json);
    let mm = ModManager::new(game_dir);
    let mods = mm.list_mods(&mc_version);
    let mods_dir = mm.mods_dir(&mc_version);
    if json {
        let value = serde_json::json!({
            "instance": mc_version,
            "mods": mods.iter().map(|(name, enabled, size)| {
                let mut item = serde_json::json!({
                    "file": name,
                    "enabled": enabled,
                    "size": size,
                });
                if detail {
                    let disk_name = if *enabled { name.clone() } else { format!("{name}.disabled") };
                    if let Some(meta) = crate::mod_manager::read_mod_meta(&mods_dir.join(disk_name)) {
                        item["meta"] = serde_json::to_value(meta).unwrap_or(serde_json::Value::Null);
                    }
                }
                item
            }).collect::<Vec<_>>(),
            "enabled": mods.iter().filter(|(_, enabled, _)| *enabled).count(),
            "disabled": mods.iter().filter(|(_, enabled, _)| !*enabled).count(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    crate::log::header(&format!("Mods for {}", mc_version));
    if mods.is_empty() {
        crate::warn_msg!("No mods installed for {}.", mc_version);
        crate::info!(
            "Install: hot-rs-launcher install-mod <slug> -v {}",
            mc_version
        );
        return;
    }

    for (name, enabled, size) in &mods {
        let status = if *enabled { "[enabled] " } else { "[DISABLED]" };
        if detail {
            let disk_name = if *enabled {
                name.clone()
            } else {
                format!("{name}.disabled")
            };
            let meta = crate::mod_manager::read_mod_meta(&mods_dir.join(disk_name));
            let extra = match meta {
                Some(m) => {
                    let title = m.name.or(m.id).unwrap_or_else(|| name.clone());
                    let ver = m.version.map(|v| format!(" v{v}")).unwrap_or_default();
                    let ldr = m.loader.map(|l| format!(" [{l}]")).unwrap_or_default();
                    format!("{title}{ver}{ldr}")
                }
                None => name.clone(),
            };
            println!(
                "  {} {: <52} {:>8.1} KB",
                status,
                crate::tui::theme::truncate_chars(&extra, 52),
                *size as f64 / 1024.0
            );
        } else {
            println!(
                "  {} {: <50} {:>8.1} KB",
                status,
                name,
                *size as f64 / 1024.0
            );
        }
    }
    let enabled_count = mods.iter().filter(|(_, e, _)| *e).count();
    let disabled_count = mods.iter().filter(|(_, e, _)| !*e).count();
    crate::info!("{} enabled, {} disabled", enabled_count, disabled_count);
}

#[allow(clippy::too_many_arguments)]
fn cmd_search(
    game_dir: &std::path::Path,
    query: Option<String>,
    limit: u32,
    mc_version: Option<String>,
    loader: Option<&str>,
    page: u32,
    sort: String,
    category: Option<String>,
    browse: bool,
    interactive: bool,
    assume_yes: bool,
    no_deps: bool,
    enable_pack: bool,
    install_loader: bool,
    json: bool,
) {
    cmd_search_kind(
        game_dir,
        crate::discover::DiscoverKind::Mods,
        query,
        limit,
        mc_version,
        loader,
        page,
        sort,
        category,
        browse,
        interactive,
        assume_yes,
        no_deps,
        enable_pack,
        install_loader,
        json,
    );
}

#[allow(clippy::too_many_arguments)]
fn cmd_search_kind(
    game_dir: &std::path::Path,
    kind: crate::discover::DiscoverKind,
    query: Option<String>,
    limit: u32,
    mc_version: Option<String>,
    loader: Option<&str>,
    page: u32,
    sort: String,
    category: Option<String>,
    browse: bool,
    interactive: bool,
    assume_yes: bool,
    no_deps: bool,
    enable_pack: bool,
    install_loader: bool,
    json: bool,
) {
    let instance = mc_version.or_else(|| {
        ModManager::list_installed_versions(game_dir)
            .last()
            .cloned()
    });
    let base_mc = instance
        .as_deref()
        .map(|id| crate::instance::instance_base(game_dir, id));
    let query = query.unwrap_or_default();
    let query = query.trim().to_string();
    let browse = browse || query.is_empty();
    let sort = if browse { "downloads" } else { sort.as_str() };
    let mut value = crate::discover::search(
        kind,
        &query,
        sort,
        page.saturating_sub(1),
        limit,
        base_mc.as_deref(),
        loader,
        category.as_deref(),
    )
    .unwrap_or_else(|error| crate::die!(format!("Search failed: {error}")));
    if kind == crate::discover::DiscoverKind::Mods {
        if let Some(instance) = instance.as_deref() {
            crate::discover::mark_installed_mods(&mut value, game_dir, instance);
        }
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    let hits = value["hits"].as_array().cloned().unwrap_or_default();
    let total = value["total_hits"].as_u64().unwrap_or(hits.len() as u64);
    let mode = if browse { "Browse" } else { "Search" };
    let scope = instance
        .as_deref()
        .map(|instance| format!(" · Minecraft {instance}"))
        .unwrap_or_default();
    let loader_scope = loader
        .map(|loader| format!(" · {loader}"))
        .unwrap_or_default();
    crate::log::header(&format!(
        "{mode} {}{scope}{loader_scope}",
        kind.title(false)
    ));
    if hits.is_empty() {
        crate::warn_msg!("No results found.");
        return;
    }
    for (index, hit) in hits.iter().enumerate() {
        let title = hit["title"]
            .as_str()
            .or_else(|| hit["slug"].as_str())
            .unwrap_or("?");
        let slug = hit["slug"].as_str().unwrap_or("?");
        let author = hit["author"].as_str().unwrap_or("?");
        let downloads = hit["downloads"].as_u64().unwrap_or(0);
        let installed = hit["_installed"].as_bool().unwrap_or(false);
        let installed_version = hit["_installed_version"].as_str().unwrap_or("");
        let marker = if installed {
            if installed_version.is_empty() {
                "  [installed]".to_string()
            } else {
                format!("  [installed {installed_version}]")
            }
        } else {
            String::new()
        };
        println!("  [{:>2}.] {}{}", index + 1, title, marker);
        println!(
            "       slug: {slug}  ·  by {author}  ·  {} downloads",
            format_num(downloads)
        );
        let labels: Vec<&str> = hit["categories"]
            .as_array()
            .map(|values| values.iter().filter_map(|value| value.as_str()).collect())
            .unwrap_or_default();
        if kind == crate::discover::DiscoverKind::Shaders {
            let support = crate::content::ShaderSupport::from_labels(labels.iter().copied());
            println!("       shader loaders: {}", support.summary(false));
        }
        if !labels.is_empty() {
            println!("       categories: {}", labels.join(", "));
        }
        if let Some(description) = hit["description"].as_str() {
            if !description.is_empty() {
                println!(
                    "       {}",
                    description.chars().take(110).collect::<String>()
                );
            }
        }
        println!();
    }
    crate::info!("Page {} · {} result(s) · total {}", page, hits.len(), total);
    if (page as u64) * (limit as u64) < total {
        crate::info!("Next page: --page {}", page + 1);
    }
    crate::info!(
        "Open project detail & pick version: hot-rs-launcher detail <slug> -v {} [--install]",
        instance.as_deref().unwrap_or("<version>")
    );

    if interactive {
        use std::io::{IsTerminal, Write};
        if !std::io::stdin().is_terminal() {
            crate::warn_msg!("--interactive requires a TTY; skipping interactive prompt.");
            return;
        }
        print!(
            "\n  Enter result # (1-{}) to enter detail page (or Enter to quit): ",
            hits.len()
        );
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_ok() {
            let trimmed = line.trim();
            if let Ok(num) = trimmed.parse::<usize>() {
                if (1..=hits.len()).contains(&num) {
                    if let Some(slug) = hits[num - 1]["slug"].as_str() {
                        cmd_project_detail(
                            game_dir,
                            Some(slug.to_string()),
                            instance,
                            loader,
                            None,
                            "all",
                            false,
                            20,
                            true,
                            None,
                            assume_yes,
                            no_deps,
                            enable_pack,
                            install_loader,
                            None,
                            false,
                        );
                    }
                }
            }
        }
    }
}

fn cmd_download_resourcepack(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    slug: &str,
    version_id: Option<&str>,
    enable: bool,
) {
    let instance = resolve_mc_version(mc_version, game_dir);
    crate::log::header(&format!("Download resource pack · {}", instance));
    let report = crate::discover::install_resourcepack_version(
        game_dir, &instance, slug, version_id, enable,
    )
    .unwrap_or_else(|error| crate::die!(format!("Install failed: {error}")));
    crate::success!(
        "Installed '{}' ({}) for Minecraft {}.",
        report.title,
        report.file,
        instance
    );
    if report.enabled {
        crate::info!("Enabled for the next launch.");
    } else {
        crate::info!(
            "Enable with: hot-rs-launcher enable-resourcepack '{}' -v {}",
            report.file,
            instance
        );
    }
}

fn cmd_download_shader(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    slug: &str,
    version_id: Option<&str>,
    enable: bool,
    install_loader: bool,
) {
    let instance = resolve_mc_version(mc_version, game_dir);
    crate::log::header(&format!("Download shader pack · {}", instance));
    let report =
        crate::discover::install_shader_version(game_dir, &instance, slug, version_id, enable)
            .unwrap_or_else(|error| crate::die!(format!("Install failed: {error}")));
    crate::success!(
        "Installed '{}' ({}) for Minecraft {}.",
        report.title,
        report.file,
        instance
    );
    crate::info!("Shader loaders: {}", report.support.summary(false));

    let manager = ContentManager::new(game_dir);
    let status = manager.shader_loader_status(&instance);
    let instance_loader = InstanceManager::new(game_dir)
        .loaders(&instance)
        .first()
        .cloned();
    if report.support.iris && !status.iris {
        match instance_loader
            .as_deref()
            .and_then(crate::discover::shader_loader_mod)
        {
            Some((mod_slug, title)) => {
                if install_loader {
                    crate::info!("Installing {} for Iris support...", title);
                    match ModManager::new(game_dir).install_with(
                        mod_slug,
                        &instance,
                        instance_loader.as_deref(),
                        None,
                        DependencyMode::Auto,
                    ) {
                        Ok(_) => crate::success!("{} installed.", title),
                        Err(error) => {
                            crate::error_msg!("{} install failed: {}", title, error);
                        }
                    }
                } else {
                    crate::info!(
                        "Install {} with: hot-rs-launcher install-mod {} -v {} --loader {} --yes",
                        title,
                        mod_slug,
                        instance,
                        instance_loader.as_deref().unwrap_or("fabric")
                    );
                }
            }
            None => {
                crate::warn_msg!(
                    "This shader supports Iris, but '{}' has no Fabric/NeoForge/Forge loader. Install a loader first.",
                    instance
                );
            }
        }
    }
    if report.support.optifine && !status.optifine {
        crate::info!(
            "OptiFine is also supported; install OptiFine manually from https://optifine.net/downloads (the launcher does not run its installer)."
        );
    }
    if report.support.is_empty() {
        crate::warn_msg!("Shader loader support is unknown; check the project page.");
    }
    if report.enabled {
        crate::info!("Enabled for the next launch.");
    } else {
        crate::info!(
            "Enable with: hot-rs-launcher enable-shader '{}' -v {}",
            report.file,
            instance
        );
    }
}

fn cmd_list_shaders(game_dir: &std::path::Path, mc_version: Option<String>, json: bool) {
    let instance = resolve_mc_version_quiet(mc_version, game_dir, json);
    let manager = ContentManager::new(game_dir);
    let shaders = manager.list_shaders(&instance);
    let status = manager.shader_loader_status(&instance);
    if json {
        let value = serde_json::json!({
            "instance": instance,
            "loaders": {"iris": status.iris, "optifine": status.optifine},
            "shaders": shaders.iter().map(|shader| serde_json::json!({
                "file": shader.file,
                "enabled": shader.enabled,
                "is_dir": shader.is_dir,
                "size": shader.size,
                "title": shader.title,
                "project": shader.project,
                "iris": shader.support.map(|support| support.iris).unwrap_or(false),
                "optifine": shader.support.map(|support| support.optifine).unwrap_or(false),
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    crate::log::header(&format!("Shader packs · {}", instance));
    crate::info!("Shader loader: {}", status.summary(false));
    if shaders.is_empty() {
        crate::warn_msg!("No shader packs installed for '{}'.", instance);
        crate::info!(
            "Browse with: hot-rs-launcher search-shaders --browse -v {}",
            instance
        );
        return;
    }
    for shader in &shaders {
        let support = shader
            .support
            .map(|support| support.summary(false))
            .unwrap_or_else(|| "unknown".into());
        let title = shader.title.as_deref().unwrap_or(&shader.file);
        println!(
            "  {} {:<34} {:>9}  {:<20} {}",
            if shader.enabled { "[on] " } else { "[off]" },
            crate::tui::theme::truncate_chars(title, 34),
            crate::tui::theme::format_bytes(shader.size),
            support,
            if shader.is_dir { "folder" } else { "zip" }
        );
    }
    crate::info!(
        "Enable with: hot-rs-launcher enable-shader '<file>' -v {}",
        instance
    );
}

fn cmd_set_shader(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    file: Option<&str>,
    enabled: bool,
) {
    let instance = resolve_mc_version(mc_version, game_dir);
    let manager = ContentManager::new(game_dir);
    if enabled {
        let file = file.unwrap_or_else(|| crate::die!("Provide the shader pack file name."));
        manager
            .set_shader_enabled(&instance, file, true)
            .unwrap_or_else(|error| crate::die!(format!("Shader update failed: {error}")));
        crate::success!("Enabled shader pack '{}' for {}.", file, instance);
    } else {
        manager
            .disable_shader(&instance)
            .unwrap_or_else(|error| crate::die!(format!("Shader update failed: {error}")));
        crate::success!("Disabled shader packs for {}.", instance);
    }
}

fn cmd_import_shader(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    source: &std::path::Path,
) {
    let instance = resolve_mc_version(mc_version, game_dir);
    crate::log::header(&format!("Import shader pack · {}", instance));
    crate::info!("Source: {}", source.display());
    let manager = ContentManager::new(game_dir);
    let name = manager
        .import_shader(&instance, source)
        .unwrap_or_else(|error| crate::die!(format!("Import failed: {error}")));
    crate::success!("Imported shader pack '{}'.", name);
    crate::info!(
        "Enable it with: hot-rs-launcher enable-shader '{}' -v {}",
        name,
        instance
    );
}

fn cmd_delete_shader(game_dir: &std::path::Path, mc_version: Option<String>, file: &str) {
    let instance = resolve_mc_version(mc_version, game_dir);
    crate::log::header(&format!("Delete shader pack · {}", instance));
    let manager = ContentManager::new(game_dir);
    let freed = manager
        .delete_shader(&instance, file)
        .unwrap_or_else(|error| crate::die!(format!("Delete failed: {error}")));
    crate::success!(
        "Deleted shader pack '{}' ({} freed).",
        file,
        crate::tui::theme::format_bytes(freed)
    );
}

fn cmd_optimize_mods(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    loader: Option<String>,
    limit: u32,
    apply: bool,
    assume_yes: bool,
    json: bool,
) {
    let instance = resolve_mc_version(mc_version, game_dir);
    let loader = loader.or_else(|| {
        InstanceManager::new(game_dir)
            .loaders(&instance)
            .first()
            .cloned()
    });
    let Some(loader) = loader else {
        crate::die!(format!(
            "Install Fabric, Forge or NeoForge for '{}' before adding optimization mods.",
            instance
        ));
    };
    let hits =
        crate::discover::recommended_optimizations(game_dir, &instance, Some(&loader), limit)
            .unwrap_or_else(|error| crate::die!(format!("Optimization search failed: {error}")));
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&hits).unwrap_or_default()
        );
        return;
    }
    crate::log::header(&format!("Optimization Mods · {} · {}", instance, loader));
    if hits.is_empty() {
        crate::warn_msg!("No optimization mods found for this version and loader.");
        return;
    }
    for (index, hit) in hits.iter().enumerate() {
        let title = hit["title"]
            .as_str()
            .or_else(|| hit["slug"].as_str())
            .unwrap_or("?");
        let slug = hit["slug"].as_str().unwrap_or("?");
        let downloads = hit["downloads"].as_u64().unwrap_or(0);
        let installed = hit["_installed"].as_bool().unwrap_or(false);
        let version = hit["_installed_version"].as_str().unwrap_or("");
        let marker = if installed {
            if version.is_empty() {
                "  [installed]".to_string()
            } else {
                format!("  [installed {version}]")
            }
        } else {
            String::new()
        };
        println!(
            "  [{:>2}.] {:<34} {:<30} {:>12}{}",
            index + 1,
            title,
            slug,
            format_num(downloads),
            marker
        );
    }
    let missing = hits
        .iter()
        .filter(|hit| !hit["_installed"].as_bool().unwrap_or(false))
        .count();
    if apply {
        if !assume_yes {
            crate::die!(
                "Refusing to install optimization mods without --yes.",
                "Re-run with --yes after reviewing the list."
            );
        }
        let mut installed_count = 0usize;
        let mut failed = 0usize;
        for hit in hits
            .iter()
            .filter(|hit| !hit["_installed"].as_bool().unwrap_or(false))
        {
            let slug = hit["slug"].as_str().unwrap_or("");
            if slug.is_empty() {
                continue;
            }
            let title = hit["title"].as_str().unwrap_or(slug);
            match ModManager::new(game_dir).install_with(
                slug,
                &instance,
                Some(&loader),
                None,
                DependencyMode::Auto,
            ) {
                Ok(_) => {
                    installed_count += 1;
                    crate::success!("Installed {}", title);
                }
                Err(error) => {
                    failed += 1;
                    crate::error_msg!("{}: {}", title, error);
                }
            }
        }
        crate::success!(
            "{} optimization mod(s) installed, {} failed.",
            installed_count,
            failed
        );
    } else {
        crate::info!(
            "{} missing; install with: hot-rs-launcher optimize-mods -v {} --apply --yes",
            missing,
            instance
        );
    }
}

fn cmd_download_datapack(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    slug: &str,
    version_id: Option<&str>,
) {
    let instance = resolve_mc_version(mc_version, game_dir);
    crate::log::header(&format!("Download data pack · {}", instance));
    let report = crate::discover::install_datapack_version(game_dir, &instance, slug, version_id)
        .unwrap_or_else(|error| crate::die!(format!("Install failed: {error}")));
    crate::success!(
        "Installed data pack '{}' ({}) for Minecraft {}.",
        report.title,
        report.file,
        instance
    );
}

fn cmd_download_modpack(
    game_dir: &std::path::Path,
    slug: &str,
    version_id: Option<&str>,
    name: Option<&str>,
    install_loader: bool,
    java_path: Option<&str>,
) {
    crate::log::header(&format!("Download Modrinth modpack · {slug}"));
    let report = crate::discover::install_modpack_version(game_dir, slug, version_id, name)
        .unwrap_or_else(|error| crate::die!(format!("Modpack install failed: {error}")));
    crate::success!(
        "Imported modpack '{}' as instance '{}' (MC {}).",
        slug,
        report.id,
        report.base
    );
    if install_loader {
        if let Some(ref loader_name) = report.loader {
            let loader_ver = report.loader_version.as_deref();
            match loader_name.as_str() {
                "fabric" => cmd_install_fabric(game_dir, Some(report.id.clone()), loader_ver),
                "quilt" => cmd_install_quilt(game_dir, Some(report.id.clone()), loader_ver),
                "forge" => {
                    cmd_install_forge(game_dir, Some(report.id.clone()), loader_ver, java_path)
                }
                "neoforge" => {
                    cmd_install_neoforge(game_dir, Some(report.id.clone()), loader_ver, java_path)
                }
                other => crate::warn_msg!("Unknown modpack loader '{other}' — install manually."),
            }
        }
    } else if let Some(ref loader_name) = report.loader {
        crate::info!(
            "Install its loader: hot-rs-launcher install-{loader_name} -v {}",
            report.id
        );
    }
}

fn print_version_detail_block(v: &crate::discover::VersionDetail) {
    let channel = v.version_type.to_uppercase();
    let star = if v.recommended {
        "★ RECOMMENDED · "
    } else {
        ""
    };
    println!("  {star}{} ({}) [{}]", v.name, v.version_number, channel);
    println!(
        "    version id: {}  ·  file: {} ({})  ·  date: {}  ·  {} downloads",
        v.id,
        v.filename,
        crate::tui::theme::format_bytes(v.file_size),
        v.date_published,
        format_num(v.downloads)
    );
    println!(
        "    MC versions: {}",
        if v.game_versions.is_empty() {
            "—".into()
        } else {
            v.game_versions.join(", ")
        }
    );
    println!(
        "    loaders:     {}",
        if v.loaders.is_empty() {
            "—".into()
        } else {
            v.loaders.join(", ")
        }
    );
    if !v.reasons_en.is_empty() {
        println!("    match:       {}", v.reasons_en.join(" · "));
    }
    if v.dependencies.is_empty() {
        println!("    dependencies: none (standalone)");
    } else {
        println!("    dependencies ({}):", v.dependencies.len());
        for dep in &v.dependencies {
            let tag = match dep.dependency_type.as_str() {
                "required" => "REQUIRED    ",
                "incompatible" => "INCOMPATIBLE",
                "optional" => "OPTIONAL    ",
                _ => "EMBEDDED    ",
            };
            let slug_part = dep
                .slug
                .as_deref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default();
            let state = match (dep.dependency_type.as_str(), dep.installed) {
                ("required", true) => "  [installed]",
                ("required", false) => "  [missing — auto-install]",
                ("incompatible", true) => "  [CONFLICT: installed!]",
                (_, true) => "  [installed]",
                _ => "",
            };
            println!("      [{tag}] {}{slug_part}{state}", dep.title);
        }
    }
    if !v.changelog.is_empty() {
        println!("    changelog:");
        for line in v.changelog.lines().take(5) {
            println!("      {}", crate::tui::theme::truncate_chars(line, 92));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn install_detail_version(
    game_dir: &std::path::Path,
    detail: &crate::discover::ProjectDetail,
    chosen: &crate::discover::VersionDetail,
    instance: Option<String>,
    loader: Option<&str>,
    assume_yes: bool,
    no_deps: bool,
    enable_pack: bool,
    install_loader: bool,
    java_path: Option<&str>,
) {
    match detail.project_type.as_str() {
        "mod" => {
            let inst = resolve_mc_version(instance, game_dir);
            let deps_mode = if no_deps {
                DependencyMode::Skip
            } else if assume_yes {
                DependencyMode::Auto
            } else {
                DependencyMode::Ask
            };
            let effective_loader = loader
                .or(detail.target_loader.as_deref())
                .or_else(|| chosen.loaders.first().map(String::as_str));
            cmd_install_mod(
                game_dir,
                Some(detail.slug.clone()),
                Some(inst),
                effective_loader,
                Some(chosen.id.as_str()),
                deps_mode,
            );
        }
        "resourcepack" => {
            let _ = enable_pack;
            cmd_download_resourcepack(
                game_dir,
                instance,
                &detail.slug,
                Some(chosen.id.as_str()),
                true,
            );
        }
        "shader" => {
            let _ = enable_pack;
            cmd_download_shader(
                game_dir,
                instance,
                &detail.slug,
                Some(chosen.id.as_str()),
                true,
                install_loader,
            );
        }
        "datapack" => {
            cmd_download_datapack(game_dir, instance, &detail.slug, Some(chosen.id.as_str()));
        }
        "modpack" => {
            cmd_download_modpack(
                game_dir,
                &detail.slug,
                Some(chosen.id.as_str()),
                None,
                install_loader,
                java_path,
            );
        }
        other => crate::die!(format!(
            "Unsupported Modrinth project type '{other}' for installation."
        )),
    }
}

#[allow(clippy::too_many_arguments)]
fn cmd_project_detail(
    game_dir: &std::path::Path,
    query: Option<String>,
    mc_version: Option<String>,
    loader: Option<&str>,
    filter: Option<&str>,
    channel_raw: &str,
    show_all: bool,
    limit: usize,
    do_install: bool,
    explicit_version: Option<&str>,
    assume_yes: bool,
    no_deps: bool,
    enable_pack: bool,
    install_loader: bool,
    java_path: Option<&str>,
    json: bool,
) {
    let slug = query.unwrap_or_else(|| {
        crate::die!(
            "Please provide a Modrinth project slug or ID.\n  Example: hot-rs-launcher detail sodium -v 1.21.4"
        );
    });
    let instance = mc_version.or_else(|| {
        ModManager::list_installed_versions(game_dir)
            .last()
            .cloned()
    });
    let detail =
        crate::discover::fetch_project_detail(game_dir, &slug, instance.as_deref(), loader)
            .unwrap_or_else(|e| {
                crate::die!(format!("Cannot load project detail for '{slug}': {e}"))
            });

    let channel = crate::discover::ChannelFilter::parse(channel_raw);
    let mut compat_only =
        !show_all && (detail.target_mc.is_some() || detail.target_loader.is_some());
    let filter_indices = |compat: bool| -> Vec<usize> {
        let mut idx = detail.filtered_versions(
            None,
            None,
            channel,
            crate::discover::DetailSort::Recommended,
            compat,
        );
        if let Some(q) = filter.map(str::trim).filter(|s| !s.is_empty()) {
            let q = q.to_ascii_lowercase();
            idx.retain(|&i| {
                let v = &detail.versions[i];
                v.version_number.to_ascii_lowercase().contains(&q)
                    || v.id.to_ascii_lowercase().contains(&q)
                    || v.name.to_ascii_lowercase().contains(&q)
                    || v.game_versions
                        .iter()
                        .any(|g| g.to_ascii_lowercase().contains(&q))
                    || v.loaders
                        .iter()
                        .any(|l| l.to_ascii_lowercase().contains(&q))
            });
        }
        idx
    };

    let mut visible_indices = filter_indices(compat_only);
    let mut fell_back_to_all = false;
    if visible_indices.is_empty() && compat_only && !detail.versions.is_empty() {
        compat_only = false;
        fell_back_to_all = true;
        visible_indices = filter_indices(false);
    }

    if json && !do_install {
        let shown: Vec<&crate::discover::VersionDetail> = visible_indices
            .iter()
            .take(limit.max(1))
            .map(|&i| &detail.versions[i])
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "project": {
                    "id": detail.id,
                    "slug": detail.slug,
                    "project_type": detail.project_type,
                    "title": detail.title,
                    "description": detail.description,
                    "categories": detail.categories,
                    "downloads": detail.downloads,
                    "followers": detail.followers,
                    "license": detail.license,
                    "client_side": detail.client_side,
                    "server_side": detail.server_side,
                    "updated": detail.updated,
                    "project_url": detail.project_url,
                    "source_url": detail.source_url,
                    "issues_url": detail.issues_url,
                    "supported_loaders": detail.supported_loaders,
                    "supported_mc_versions": detail.supported_mc_versions,
                    "installed_version": detail.installed_version,
                },
                "target_mc": detail.target_mc,
                "target_loader": detail.target_loader,
                "recommended": detail.recommended_version(),
                "total_versions": detail.versions.len(),
                "matched_versions": visible_indices.len(),
                "versions": shown,
            }))
            .unwrap_or_default()
        );
        return;
    }

    let type_tag = match detail.project_type.as_str() {
        "mod" => "MOD",
        "resourcepack" => "RESOURCE PACK",
        "shader" => "SHADER",
        "datapack" => "DATA PACK",
        "modpack" => "MODPACK",
        other => other,
    };
    crate::log::header(&format!("{}  [{}]", detail.title, type_tag));

    println!("  slug:          {}  (id: {})", detail.slug, detail.id);
    println!(
        "  stats:         {} downloads  ·  {} followers  ·  license {}  ·  updated {}",
        format_num(detail.downloads),
        format_num(detail.followers),
        detail.license,
        detail.updated
    );
    println!(
        "  client/server: {} / {}",
        detail.client_side, detail.server_side
    );
    if !detail.categories.is_empty() {
        println!("  categories:    {}", detail.categories.join(", "));
    }
    println!("  modrinth:      {}", detail.project_url);
    if let Some(ref src) = detail.source_url {
        println!("  source:        {src}");
    }
    if let Some(ref issues) = detail.issues_url {
        println!("  issues:        {issues}");
    }
    if let Some(ref inst_ver) = detail.installed_version {
        println!("  installed:     {inst_ver}");
    }
    if !detail.description.is_empty() {
        println!("\n  {}", detail.description);
    }

    let loader_summary = crate::discover::summarize_detail_loaders(&detail);
    if !loader_summary.is_empty() {
        println!("\n  Supported loaders (highest MC version):");
        for (l, (mc, ver)) in &loader_summary {
            println!("    {: <12} <= MC {: <10} latest: {}", l, mc, ver);
        }
    }
    if !detail.supported_mc_versions.is_empty() {
        let top_mc: Vec<&str> = detail
            .supported_mc_versions
            .iter()
            .take(14)
            .map(String::as_str)
            .collect();
        let suffix = if detail.supported_mc_versions.len() > 14 {
            format!(" (+{} more)", detail.supported_mc_versions.len() - 14)
        } else {
            String::new()
        };
        println!("\n  Supported MC versions: {}{}", top_mc.join(", "), suffix);
    }

    if let Some(rec) = detail.recommended_version() {
        let scope_mc = detail.target_mc.as_deref().unwrap_or("any MC");
        let scope_loader = detail.target_loader.as_deref().unwrap_or("any loader");
        println!("\n  ── ★ Smart Recommendation (target: {scope_mc} · {scope_loader}) ──");
        print_version_detail_block(rec);
    } else if detail.target_mc.is_some() || detail.target_loader.is_some() {
        crate::warn_msg!(
            "No version directly matches target MC {} / loader {}.",
            detail.target_mc.as_deref().unwrap_or("any"),
            detail.target_loader.as_deref().unwrap_or("any")
        );
    }

    let print_table = |indices: &[usize], max_rows: usize| {
        println!(
            "\n  Versions ({} shown of {} matched / {} total{}):",
            indices.len().min(max_rows),
            indices.len(),
            detail.versions.len(),
            if fell_back_to_all {
                ", showing all — no direct match"
            } else {
                ""
            }
        );
        for (slot, &i) in indices.iter().take(max_rows).enumerate() {
            let v = &detail.versions[i];
            let star = if v.recommended { "★" } else { " " };
            let ch = match v.version_type.as_str() {
                "release" => "R",
                "beta" => "B",
                _ => "A",
            };
            let mc_short = if v.game_versions.len() > 3 {
                format!(
                    "{}..{} ({})",
                    v.game_versions.first().map(String::as_str).unwrap_or("?"),
                    v.game_versions.last().map(String::as_str).unwrap_or("?"),
                    v.game_versions.len()
                )
            } else {
                v.game_versions.join(",")
            };
            let ld_short = v.loaders.join(",");
            let req_deps: Vec<&str> = v.required_deps().map(|d| d.title.as_str()).collect();
            let dep_note = if req_deps.is_empty() {
                String::new()
            } else {
                format!("  deps: {}", req_deps.join(", "))
            };
            println!(
                "  [{:>2}] {star} [{ch}] {:<24} MC {:<18} [{:<14}] {:>8}  {}{}",
                slot + 1,
                crate::tui::theme::truncate_chars(&v.version_number, 24),
                crate::tui::theme::truncate_chars(&mc_short, 18),
                crate::tui::theme::truncate_chars(&ld_short, 14),
                crate::tui::theme::format_bytes(v.file_size),
                v.date_published,
                crate::tui::theme::truncate_chars(&dep_note, 36),
            );
        }
    };

    let show_limit = limit.max(10);
    print_table(&visible_indices, show_limit);

    if do_install {
        if let Some(vid) = explicit_version {
            let chosen = detail
                .versions
                .iter()
                .find(|v| v.id == vid || v.version_number == vid)
                .cloned()
                .unwrap_or_else(|| {
                    crate::die!(format!("Version '{vid}' not found for '{}'", detail.title))
                });
            install_detail_version(
                game_dir,
                &detail,
                &chosen,
                instance,
                loader,
                assume_yes,
                no_deps,
                enable_pack,
                install_loader,
                java_path,
            );
            return;
        }
        use std::io::{IsTerminal, Write};
        if assume_yes || !std::io::stdin().is_terminal() {
            let chosen = detail
                .recommended_version()
                .or_else(|| visible_indices.first().map(|&i| &detail.versions[i]))
                .cloned()
                .unwrap_or_else(|| {
                    crate::die!(format!(
                        "No installable version found for '{}'. Pass --all or --mod-version <ID>.",
                        detail.title
                    ))
                });
            install_detail_version(
                game_dir,
                &detail,
                &chosen,
                instance,
                loader,
                true,
                no_deps,
                enable_pack,
                install_loader,
                java_path,
            );
            return;
        }

        let mut showing_all_interactive = !compat_only;
        let mut current_indices = visible_indices;
        loop {
            let rec_hint = if detail.recommended_version().is_some() {
                "Enter=★recommended, "
            } else {
                ""
            };
            print!(
                "\n  Pick version ({rec_hint}1-{}, 'd <n>' inspect deps, 'a' toggle all, 'q' cancel): ",
                current_indices.len().min(show_limit)
            );
            let _ = std::io::stdout().flush();
            let mut input = String::new();
            if std::io::stdin().read_line(&mut input).is_err() {
                return;
            }
            let trimmed = input.trim();
            if trimmed.eq_ignore_ascii_case("q") {
                crate::info!("Cancelled.");
                return;
            }
            if trimmed.eq_ignore_ascii_case("a") {
                showing_all_interactive = !showing_all_interactive;
                current_indices = filter_indices(!showing_all_interactive);
                print_table(&current_indices, show_limit);
                continue;
            }
            if let Some(rest) = trimmed
                .strip_prefix("d ")
                .or_else(|| trimmed.strip_prefix("D "))
            {
                if let Ok(num) = rest.trim().parse::<usize>() {
                    if let Some(&idx) = current_indices.get(num.saturating_sub(1)) {
                        println!();
                        print_version_detail_block(&detail.versions[idx]);
                        continue;
                    }
                }
                crate::warn_msg!("Invalid version number.");
                continue;
            }
            let chosen = if trimmed.is_empty() {
                detail
                    .recommended_version()
                    .or_else(|| current_indices.first().map(|&i| &detail.versions[i]))
                    .cloned()
            } else if let Ok(num) = trimmed.parse::<usize>() {
                current_indices
                    .get(num.saturating_sub(1))
                    .map(|&idx| detail.versions[idx].clone())
            } else {
                detail
                    .versions
                    .iter()
                    .find(|v| v.id == trimmed || v.version_number == trimmed)
                    .cloned()
            };
            let Some(chosen) = chosen else {
                crate::warn_msg!("Invalid choice. Enter a number, 'd <n>', 'a', or 'q'.");
                continue;
            };
            println!();
            print_version_detail_block(&chosen);
            install_detail_version(
                game_dir,
                &detail,
                &chosen,
                instance,
                loader,
                assume_yes,
                no_deps,
                enable_pack,
                install_loader,
                java_path,
            );
            return;
        }
    }

    let inst_hint = instance.as_deref().unwrap_or("<version>");
    let rec_flag = detail
        .recommended_version_id
        .as_deref()
        .map(|id| format!(" --mod-version {id}"))
        .unwrap_or_default();
    let install_cmd = match detail.project_type.as_str() {
        "resourcepack" => format!(
            "hot-rs-launcher download-resourcepack {} -v {inst_hint}{rec_flag} --enable",
            detail.slug
        ),
        "shader" => format!(
            "hot-rs-launcher download-shader {} -v {inst_hint}{rec_flag} --enable",
            detail.slug
        ),
        "datapack" => format!(
            "hot-rs-launcher download-datapack {} -v {inst_hint}{rec_flag}",
            detail.slug
        ),
        "modpack" => format!(
            "hot-rs-launcher download-modpack {}{rec_flag} --install-loader",
            detail.slug
        ),
        _ => format!(
            "hot-rs-launcher install-mod {} -v {inst_hint}{rec_flag}",
            detail.slug
        ),
    };
    println!("\n  Quick install: {install_cmd}");
    println!(
        "  Interactive:   hot-rs-launcher detail {} -v {inst_hint} --install",
        detail.slug
    );
}

fn cmd_install_fabric(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    loader_version: Option<&str>,
) {
    let mc_version = resolve_mc_version_or_latest(mc_version, game_dir);
    crate::log::header("Install Fabric Loader");
    crate::info!("Target MC version: {}", mc_version);

    let fm = FabricManager::new(game_dir);
    let (all_jars, profile) = fm
        .install(&mc_version, loader_version)
        .unwrap_or_else(|e| crate::die!(format!("Fabric install failed: {}", e)));

    crate::success!("Fabric Loader installed successfully!");
    println!("    MC Version: {}", mc_version);
    println!("    Profile:    {}", profile["id"].as_str().unwrap_or("?"));
    println!(
        "    Libraries:  {} jars -> {}",
        all_jars.len(),
        game_dir.join("libraries").display()
    );
    println!(
        "\n  Launch with: hot-rs-launcher play -v {} --fabric",
        mc_version
    );
}

fn cmd_install_quilt(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    loader_version: Option<&str>,
) {
    let mc_version = resolve_mc_version_or_latest(mc_version, game_dir);
    crate::log::header("Install Quilt Loader");
    crate::info!("Target MC version: {}", mc_version);

    let qm = QuiltManager::new(game_dir);
    let (all_jars, profile) = qm
        .install(&mc_version, loader_version)
        .unwrap_or_else(|e| crate::die!(format!("Quilt install failed: {}", e)));

    crate::success!("Quilt Loader installed successfully!");
    println!("    MC Version: {}", mc_version);
    println!("    Profile:    {}", profile["id"].as_str().unwrap_or("?"));
    println!(
        "    Libraries:  {} jars -> {}",
        all_jars.len(),
        game_dir.join("libraries").display()
    );
    println!(
        "\n  Launch with: hot-rs-launcher play -v {} --quilt",
        mc_version
    );
}

fn cmd_install_forge(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    loader_version: Option<&str>,
    java: Option<&str>,
) {
    let mc_version = resolve_mc_version_or_latest(mc_version, game_dir);
    crate::log::header("Install Forge Loader");
    crate::info!("Target MC version: {}", mc_version);

    let fm = ForgeManager::new(game_dir);
    let (installed_id, profile) = fm
        .install(&mc_version, loader_version, java)
        .unwrap_or_else(|e| crate::die!(format!("Forge install failed: {}", e)));

    crate::success!("Forge Loader installed successfully!");
    println!("    MC Version: {}", mc_version);
    println!("    Version ID: {}", installed_id);
    println!(
        "    Main Class: {}",
        profile["mainClass"].as_str().unwrap_or("?")
    );
    println!(
        "\n  Launch with: hot-rs-launcher play -v {} --forge",
        mc_version
    );
}

fn cmd_install_neoforge(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    loader_version: Option<&str>,
    java: Option<&str>,
) {
    let mc_version = resolve_mc_version_or_latest(mc_version, game_dir);
    crate::log::header("Install NeoForge Loader");
    crate::info!("Target MC version: {}", mc_version);

    let nm = NeoForgeManager::new(game_dir);
    let (installed_id, profile) = nm
        .install(&mc_version, loader_version, java)
        .unwrap_or_else(|e| crate::die!(format!("NeoForge install failed: {}", e)));

    crate::success!("NeoForge Loader installed successfully!");
    println!("    MC Version: {}", mc_version);
    println!("    Version ID: {}", installed_id);
    println!(
        "    Main Class: {}",
        profile["mainClass"].as_str().unwrap_or("?")
    );
    println!(
        "\n  Launch with: hot-rs-launcher play -v {} --neoforge",
        mc_version
    );
}

fn cmd_install_mod(
    game_dir: &std::path::Path,
    query: Option<String>,
    mc_version: Option<String>,
    loader: Option<&str>,
    mod_version: Option<&str>,
    dependencies: DependencyMode,
) {
    let slug = query.unwrap_or_else(|| {
        crate::die!(
            "Please provide a mod slug.\n  Example: hot-rs-launcher install-mod sodium -v 1.21.4"
        );
    });
    let mc_version = resolve_mc_version(mc_version, game_dir);

    crate::log::header(&format!("Install Mod for MC {}", mc_version));

    let mm = ModManager::new(game_dir);
    let (_paths, _version_data, project) = mm
        .install_with(&slug, &mc_version, loader, mod_version, dependencies)
        .unwrap_or_else(|error| crate::die!(error));

    let title = project["title"].as_str().unwrap_or(&slug);
    let source = project["source"].as_str().unwrap_or("modrinth");
    crate::success!(
        "{} installed for Minecraft {} (source: {})!",
        title,
        mc_version,
        source
    );

    // Check which loader is installed for launch hint
    for l in &["fabric", "quilt", "neoforge", "forge"] {
        if crate::instance::loader_profile_path(game_dir, l, &mc_version).is_some() {
            println!(
                "  Launch with: hot-rs-launcher play -v {} --{}",
                mc_version, l
            );
            return;
        }
    }
    println!(
        "  Install a loader first, e.g.: hot-rs-launcher install-fabric -v {}",
        mc_version
    );
    println!(
        "  Then launch: hot-rs-launcher play -v {} --fabric",
        mc_version
    );
}

fn cmd_disable_mod(
    game_dir: &std::path::Path,
    query: Option<String>,
    mc_version: Option<String>,
    all: bool,
) {
    let mc_version = resolve_mc_version(mc_version, game_dir);
    let mm = ModManager::new(game_dir);
    if all {
        let count = mm.set_all_mods_enabled(&mc_version, false);
        crate::success!("Disabled {} mod(s) for Minecraft {}", count, mc_version);
        return;
    }
    let slug = query.unwrap_or_else(|| {
        crate::die!("Provide a mod slug/name to disable, or pass --all to disable every mod.")
    });
    if mm.disable_mod(&slug, &mc_version) {
        crate::success!("Disabled '{}' for Minecraft {}", slug, mc_version);
    } else {
        crate::die!(format!(
            "No mod matching '{}' found for {}",
            slug, mc_version
        ));
    }
}

fn cmd_enable_mod(
    game_dir: &std::path::Path,
    query: Option<String>,
    mc_version: Option<String>,
    all: bool,
) {
    let mc_version = resolve_mc_version(mc_version, game_dir);
    let mm = ModManager::new(game_dir);
    if all {
        let count = mm.set_all_mods_enabled(&mc_version, true);
        crate::success!("Enabled {} mod(s) for Minecraft {}", count, mc_version);
        return;
    }
    let slug = query.unwrap_or_else(|| {
        crate::die!("Provide a mod slug/name to enable, or pass --all to enable every mod.")
    });
    if mm.enable_mod(&slug, &mc_version) {
        crate::success!("Enabled '{}' for Minecraft {}", slug, mc_version);
    } else {
        crate::die!(format!(
            "No disabled mod matching '{}' found for {}",
            slug, mc_version
        ));
    }
}

fn cmd_uninstall_mod(
    game_dir: &std::path::Path,
    query: Option<String>,
    mc_version: Option<String>,
) {
    let slug = query.unwrap_or_else(|| crate::die!("Provide a mod slug/name to uninstall."));
    let mc_version = resolve_mc_version(mc_version, game_dir);
    let mm = ModManager::new(game_dir);
    let deleted = mm.uninstall_mod(&slug, &mc_version);
    if !deleted.is_empty() {
        for d in &deleted {
            crate::success!("Deleted: {}", d);
        }
    } else {
        crate::die!(format!(
            "No mod matching '{}' found for {}",
            slug, mc_version
        ));
    }
}

fn cmd_login(launcher: &mut MinecraftLauncher, manual_callback: bool) {
    let mut auth = MicrosoftAuth::new();

    crate::log::header("Microsoft Login (Browser)");
    auth.browser_login(&launcher.game_dir, manual_callback)
        .unwrap_or_else(|e| crate::die!(format!("Login failed: {}", e)));
    let uid = crate::util::format_uuid(&auth.uuid);
    launcher
        .accounts
        .set_msa(
            &auth.username,
            &uid,
            &auth.mc_token,
            &auth.refresh_token,
            auth.expires_at,
            &auth.client_id,
        )
        .unwrap_or_else(|e| crate::die!(e));

    crate::success!("Logged in as: {}", auth.username);
    crate::info!("Credentials saved. Next steps:");
    crate::info!("  hot-rs-launcher download -v <version>   # download a Minecraft version");
    crate::info!("  hot-rs-launcher play -v <version>       # launch the game");
}

fn cmd_offline(launcher: &mut MinecraftLauncher, username: &str) {
    crate::log::header(&format!("Offline Mode: {}", username));
    launcher
        .accounts
        .set_offline(username)
        .unwrap_or_else(|e| crate::die!(e));
    crate::success!("Offline account saved: {}", username);
    crate::info!("Next steps:");
    crate::info!("  hot-rs-launcher download -v <version>   # download a Minecraft version");
    crate::info!("  hot-rs-launcher play -v <version>       # launch the game");
}

fn cmd_download(launcher: &mut MinecraftLauncher, mc_version: Option<&str>, no_assets: bool) {
    crate::log::header("Download Only");
    launcher
        .download_version(mc_version, no_assets)
        .unwrap_or_else(|e| {
            crate::die!(format!("Download failed: {}", e));
        });
}

fn content_age(modified: Option<SystemTime>) -> String {
    modified
        .and_then(|time| SystemTime::now().duration_since(time).ok())
        .map(crate::tui::theme::format_duration)
        .unwrap_or_else(|| "-".into())
}

fn cmd_list_saves(game_dir: &std::path::Path, mc_version: Option<String>, json: bool) {
    let instance = resolve_mc_version_quiet(mc_version, game_dir, json);
    let saves = ContentManager::new(game_dir).list_saves(&instance);
    if json {
        let value = serde_json::json!({
            "instance": instance,
            "saves": saves.iter().map(|save| serde_json::json!({
                "folder": save.folder,
                "name": save.name,
                "version": save.version,
                "game_type": save.game_type,
                "game_mode": save.game_type.map(|code| game_mode_label(code, false)),
                "hardcore": save.hardcore,
                "size": save.size,
                "modified": save.modified_unix(),
                "has_icon": save.has_icon,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    crate::log::header(&format!("Saves · {}", instance));
    if saves.is_empty() {
        crate::warn_msg!("No worlds found for '{}'.", instance);
        crate::info!(
            "Worlds live in versions/{}/saves/. Start the game once to create one.",
            instance
        );
        return;
    }
    for save in &saves {
        let label = if save.folder != save.name {
            format!("{} ({})", save.name, save.folder)
        } else {
            save.name.clone()
        };
        let mode = save
            .game_type
            .map(|code| game_mode_label(code, false))
            .unwrap_or("unknown");
        let version = save.version.as_deref().unwrap_or("-");
        let hardcore = if save.hardcore { "  [hardcore]" } else { "" };
        println!(
            "  {:<40} {:<10} {:<10} {:>9}  {}{}",
            crate::tui::theme::truncate_chars(&label, 40),
            version,
            mode,
            crate::tui::theme::format_bytes(save.size),
            content_age(save.modified),
            hardcore
        );
    }
    crate::info!("{} world(s).", saves.len());
    crate::info!(
        "Back up with: hot-rs-launcher backup-save '<folder>' -v {}",
        instance
    );
}

fn cmd_backup_save(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    folder: &str,
    output: Option<PathBuf>,
) {
    let instance = resolve_mc_version(mc_version, game_dir);
    crate::log::header(&format!("Backup world · {}", instance));
    let manager = ContentManager::new(game_dir);
    let path = manager
        .backup_save(&instance, folder, output.as_deref())
        .unwrap_or_else(|error| crate::die!(format!("Backup failed: {error}")));
    let size = path.metadata().map(|meta| meta.len()).unwrap_or(0);
    crate::success!(
        "World backup: {} ({})",
        path.display(),
        crate::tui::theme::format_bytes(size)
    );
    crate::info!(
        "Import with: hot-rs-launcher import-save '{}' -v {}",
        path.display(),
        instance
    );
}

fn cmd_import_save(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    archive: &std::path::Path,
    name: Option<&str>,
) {
    let instance = resolve_mc_version(mc_version, game_dir);
    crate::log::header(&format!("Import world · {}", instance));
    crate::info!("Archive: {}", archive.display());
    let manager = ContentManager::new(game_dir);
    let folder = manager
        .import_save(&instance, archive, name)
        .unwrap_or_else(|error| crate::die!(format!("Import failed: {error}")));
    crate::success!("Imported world as '{}'.", folder);
    crate::info!(
        "Back it up again with: hot-rs-launcher backup-save '{}' -v {}",
        folder,
        instance
    );
}

fn cmd_delete_save(game_dir: &std::path::Path, mc_version: Option<String>, folder: &str) {
    let instance = resolve_mc_version(mc_version, game_dir);
    crate::log::header(&format!("Delete world · {}", instance));
    let manager = ContentManager::new(game_dir);
    let freed = manager
        .delete_save(&instance, folder)
        .unwrap_or_else(|error| crate::die!(format!("Delete failed: {error}")));
    crate::success!(
        "Deleted world '{}' ({} freed).",
        folder,
        crate::tui::theme::format_bytes(freed)
    );
}

fn cmd_list_resourcepacks(game_dir: &std::path::Path, mc_version: Option<String>, json: bool) {
    let instance = resolve_mc_version_quiet(mc_version, game_dir, json);
    let packs = ContentManager::new(game_dir).list_resourcepacks(&instance);
    if json {
        let value = serde_json::json!({
            "instance": instance,
            "resourcepacks": packs.iter().map(|pack| serde_json::json!({
                "file": pack.file,
                "enabled": pack.enabled,
                "incompatible": pack.incompatible,
                "is_dir": pack.is_dir,
                "size": pack.size,
                "pack_format": pack.pack_format,
                "description": pack.description,
                "valid": pack.valid,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    crate::log::header(&format!("Resource packs · {}", instance));
    if packs.is_empty() {
        crate::warn_msg!("No resource packs installed for '{}'.", instance);
        crate::info!(
            "Import one with: hot-rs-launcher import-resourcepack ./pack.zip -v {}",
            instance
        );
        return;
    }
    for pack in &packs {
        let status = if !pack.valid {
            "[bad]"
        } else if pack.enabled {
            "[on] "
        } else {
            "[off]"
        };
        let format = pack
            .pack_format
            .map(|value| value.to_string())
            .unwrap_or_else(|| "-".into());
        println!(
            "  {} {:<36} {:>9}  fmt {:<4} {}",
            status,
            crate::tui::theme::truncate_chars(&pack.file, 36),
            crate::tui::theme::format_bytes(pack.size),
            format,
            crate::tui::theme::one_line(&pack.description, 60)
        );
    }
    crate::info!("{} pack(s).", packs.len());
    crate::info!(
        "Toggle with: hot-rs-launcher enable-resourcepack '<file>' -v {}",
        instance
    );
}

fn cmd_set_resourcepack(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    file: &str,
    enabled: bool,
) {
    let instance = resolve_mc_version(mc_version, game_dir);
    let manager = ContentManager::new(game_dir);
    let changed = manager
        .set_resourcepack_enabled(&instance, file, enabled)
        .unwrap_or_else(|error| crate::die!(format!("Resource pack update failed: {error}")));
    let state = if enabled { "Enabled" } else { "Disabled" };
    if changed {
        crate::success!("{state} '{}' for {}.", file, instance);
    } else {
        crate::info!("'{}' is already disabled for {}.", file, instance);
    }
    if let Some(pack) = manager
        .list_resourcepacks(&instance)
        .into_iter()
        .find(|pack| pack.file == file)
    {
        if !pack.valid {
            crate::warn_msg!("This pack has no readable pack.mcmeta; Minecraft may ignore it.");
        }
        if pack.incompatible {
            crate::info!("Minecraft marks this pack as incompatible with the current version.");
        }
    }
}

fn cmd_import_resourcepack(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    source: &std::path::Path,
) {
    let instance = resolve_mc_version(mc_version, game_dir);
    crate::log::header(&format!("Import resource pack · {}", instance));
    crate::info!("Source: {}", source.display());
    let manager = ContentManager::new(game_dir);
    let name = manager
        .import_resourcepack(&instance, source)
        .unwrap_or_else(|error| crate::die!(format!("Import failed: {error}")));
    crate::success!("Imported resource pack '{}'.", name);
    crate::info!(
        "Enable it with: hot-rs-launcher enable-resourcepack '{}' -v {}",
        name,
        instance
    );
}

fn cmd_delete_resourcepack(game_dir: &std::path::Path, mc_version: Option<String>, file: &str) {
    let instance = resolve_mc_version(mc_version, game_dir);
    crate::log::header(&format!("Delete resource pack · {}", instance));
    let manager = ContentManager::new(game_dir);
    let freed = manager
        .delete_resourcepack(&instance, file)
        .unwrap_or_else(|error| crate::die!(format!("Delete failed: {error}")));
    crate::success!(
        "Deleted resource pack '{}' ({} freed).",
        file,
        crate::tui::theme::format_bytes(freed)
    );
}

fn cmd_play(launcher: &mut MinecraftLauncher, options: crate::launcher::LaunchOptions) {
    let account = launcher
        .accounts
        .for_instance(
            options.version.as_deref().unwrap_or_default(),
            options.dry_run,
        )
        .unwrap_or_else(|e| crate::die!(e));
    if account.is_none() && !options.dry_run {
        crate::die!(
            "No saved account. Run 'login' or 'offline <name>' first.",
            "  hot-rs-launcher login        # Microsoft login\n  hot-rs-launcher offline Steve # Offline mode"
        );
    }
    let exit_code = launcher.launch_with(options, account).unwrap_or_else(|e| {
        crate::die!(format!("Launch failed: {}", e));
    });
    std::process::exit(exit_code);
}

/// Id for instance commands: positional, then -v.
fn instance_arg(query: &Option<String>, mc_version: &Option<String>) -> String {
    query
        .clone()
        .or_else(|| mc_version.clone())
        .unwrap_or_else(|| {
            crate::die!(
                "Specify the instance id.",
                "Example: hot-rs-launcher remove-version -v 1.20.1 --keep-saves --dry-run"
            )
        })
}

fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let value = bytes as f64;
    if value >= GB {
        format!("{:.1} GB", value / GB)
    } else if value >= MB {
        format!("{:.1} MB", value / MB)
    } else if value >= KB {
        format!("{:.1} KB", value / KB)
    } else {
        format!("{bytes} B")
    }
}

/// Keep the TUI's active instance pointing at something that exists.
fn sync_active_version(game_dir: &std::path::Path, from: &str, to: Option<&str>) {
    if selection::saved(game_dir).ok().flatten().as_deref() == Some(from) {
        if let Err(error) = selection::save(game_dir, to) {
            crate::warn_msg!("{}", error);
        }
    }
}

fn cmd_list_java(game_dir: &std::path::Path, mc_version: Option<String>, json: bool) {
    let required = mc_version.as_ref().and_then(|id| {
        std::fs::read(
            game_dir
                .join("versions")
                .join(id)
                .join(format!("{id}.json")),
        )
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| value["javaVersion"]["majorVersion"].as_u64())
        .map(|major| major as u32)
    });
    let infos = java::detect_java(Some(game_dir));
    let recommended = required
        .and_then(|major| java::best_java(&infos, Some(major)).map(|info| info.path.clone()));
    if json {
        let value = serde_json::json!({
            "required": required,
            "recommended": recommended,
            "javas": infos.iter().map(|info| serde_json::json!({
                "path": info.path,
                "major": info.major,
                "version": info.version,
                "vendor": info.vendor,
                "arch": info.arch,
                "origin": info.origin.label(),
                "recommended": Some(&info.path) == recommended.as_ref(),
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    crate::log::header("Detected Java Runtimes");
    if infos.is_empty() {
        crate::warn_msg!("No Java runtime found.");
        crate::info!("Install Mojang's runtime: hot-rs-launcher install-java --java-major 21");
        return;
    }
    // Only mark a recommendation when a version requirement is known; without
    // one the newest runtime is not necessarily the right choice.
    for info in &infos {
        let marker = if Some(&info.path) == recommended.as_ref() {
            " *"
        } else {
            ""
        };
        println!(
            "  {:<26} {:<32} {}{}",
            info.label(),
            info.meta(),
            info.path,
            marker
        );
    }
    if let Some(required) = required {
        crate::info!(
            "{} runtime(s); * recommended for Java {}.",
            infos.len(),
            required
        );
    } else {
        crate::info!(
            "{} runtime(s). Use --java <path> to pick one; pass -v <id> for a recommendation.",
            infos.len()
        );
    }
}

fn cmd_install_java(game_dir: &std::path::Path, major: Option<u32>, threads: usize) {
    let major = major.unwrap_or_else(|| {
        crate::die!(
            "Specify the Java major version.",
            "Example: hot-rs-launcher install-java --java-major 21"
        )
    });
    crate::log::header(&format!("Install Java {}", major));
    let path = java::download_runtime_for_major(game_dir, major, threads).unwrap_or_else(|| {
        crate::die!(format!(
            "Could not install Java {} (no Mojang runtime for this platform/version).",
            major
        ))
    });
    crate::success!("Java {} installed: {}", major, path);
    crate::info!("Use it with: hot-rs-launcher play --java {}", path);
}

fn cmd_remove_version(
    game_dir: &std::path::Path,
    id: &str,
    keep_saves: bool,
    keep_mods: bool,
    dry_run: bool,
    json: bool,
) {
    let manager = InstanceManager::new(game_dir);
    if dry_run {
        let target = manager
            .removal_target(id)
            .unwrap_or_else(|e| crate::die!(e));
        let summary = serde_json::json!({"dry_run":true,"id":id,"target":target,"keep_saves":keep_saves,"keep_mods":keep_mods,"size_before":instance::dir_size(&target)});
        if json {
            println!("{summary}")
        } else {
            println!("Preview only: {summary}")
        }
        return;
    }
    crate::log::header(&format!("Remove Instance {}", id));
    let report = manager
        .remove(id, keep_saves, keep_mods)
        .unwrap_or_else(|e| crate::die!(format!("Remove failed: {e}")));
    if json {
        println!(
            "{}",
            serde_json::json!({"dry_run":false,"id":id,"removed":report.removed,"kept":report.kept,"freed_bytes":report.freed_bytes})
        );
        sync_active_version(game_dir, id, None);
        return;
    }
    for entry in &report.removed {
        println!("  removed: {}", entry);
    }
    for entry in &report.kept {
        println!("  kept:    {}", entry);
    }
    crate::success!("Freed {}.", format_size(report.freed_bytes));
    sync_active_version(game_dir, id, None);
}

fn cmd_rename_version(game_dir: &std::path::Path, from: &str, to: &str) {
    let manager = InstanceManager::new(game_dir);
    crate::log::header(&format!("Rename Instance {} -> {}", from, to));
    manager
        .rename(from, to)
        .unwrap_or_else(|e| crate::die!(format!("Rename failed: {e}")));
    crate::success!("Renamed '{}' to '{}'.", from, to);
    sync_active_version(game_dir, from, Some(to));
    crate::info!("Launch with: hot-rs-launcher play -v {}", to);
}

fn cmd_copy_version(game_dir: &std::path::Path, from: &str, to: &str) {
    let manager = InstanceManager::new(game_dir);
    crate::log::header(&format!("Copy Instance {} -> {}", from, to));
    let bytes = manager
        .copy(from, to)
        .unwrap_or_else(|e| crate::die!(format!("Copy failed: {e}")));
    crate::success!("Copied '{}' to '{}' ({}).", from, to, format_size(bytes));
    crate::info!("Launch with: hot-rs-launcher play -v {}", to);
}

fn cmd_export_modpack(
    game_dir: &std::path::Path,
    id: &str,
    loader: Option<&str>,
    output: Option<PathBuf>,
) {
    let manager = InstanceManager::new(game_dir);
    let output = output.unwrap_or_else(|| {
        game_dir.join("modpacks").join(format!(
            "{}.mrpack",
            crate::instance::sanitize_instance_id(id)
        ))
    });
    crate::log::header(&format!("Export Modpack from {}", id));
    let report = manager
        .export_modpack(id, loader, &output)
        .unwrap_or_else(|e| crate::die!(format!("Export failed: {e}")));
    crate::success!("Modpack: {}", report.path.display());
    println!(
        "  Downloads: {}   Overrides: {}",
        report.files, report.overrides
    );
    if report.offline {
        crate::warn_msg!("Modrinth was unreachable; all mods were bundled as overrides.");
    }
    crate::info!(
        "Import elsewhere with: hot-rs-launcher import-modpack '{}'",
        report.path.display()
    );
}

#[allow(clippy::too_many_arguments)]
fn cmd_import_modpack(
    game_dir: &std::path::Path,
    archive: &std::path::Path,
    name: Option<&str>,
    install_loader: bool,
    java: Option<&str>,
    cf_api_key: Option<String>,
    manual_dir: Option<PathBuf>,
    threads: usize,
    json_output: bool,
) {
    let manager = InstanceManager::new(game_dir);
    if !json_output {
        crate::log::header("Import Modpack");
        crate::info!("Archive: {}", archive.display());
    }
    let report = manager
        .import_modpack_with_options(
            archive,
            &modpack::ModpackImportOptions {
                name: name.map(String::from),
                cf_api_key,
                manual_dir,
                threads,
            },
        )
        .unwrap_or_else(|e| crate::die!(format!("Import failed: {e}")));

    let mut loader_installed = None;
    let mut loader_error = None;
    if let Some(loader) = report.loader.as_deref() {
        let installed =
            crate::instance::loader_profile_path(game_dir, loader, &report.id).is_some();
        if installed {
            if !json_output {
                crate::info!("{} is already installed for this instance.", loader);
            }
        } else if install_loader {
            if !json_output {
                crate::info!(
                    "Installing {} {}...",
                    loader,
                    report.loader_version.as_deref().unwrap_or("")
                );
            }
            if let Some(res) = asset_import::install_modpack_loader(game_dir, &report, java) {
                match res {
                    Ok(summary) => {
                        if !json_output {
                            crate::success!("{} installed ({}).", loader, summary);
                        }
                        loader_installed = Some(summary);
                    }
                    Err(error) => {
                        if !json_output {
                            crate::error_msg!("Loader install failed: {error}");
                        }
                        loader_error = Some(error);
                    }
                }
            }
        }
    }

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "id": report.id,
                "base": report.base,
                "format": report.format,
                "loader": report.loader,
                "loader_version": report.loader_version,
                "files": report.files,
                "overrides": report.overrides,
                "recommended_ram_mb": report.recommended_ram_mb,
                "loader_installed": loader_installed,
                "loader_error": loader_error,
                "missing_files": report.missing_files,
            }))
            .unwrap()
        );
        return;
    }

    crate::success!(
        "Imported {} modpack '{}' (Minecraft {}{})",
        report.format,
        report.id,
        report.base,
        report
            .loader
            .as_deref()
            .map(|loader| format!(" + {loader}"))
            .unwrap_or_default()
    );
    println!("  Downloaded: {} file(s)", report.files);
    println!("  Overrides:  {} file(s)", report.overrides);
    if let Some(ram) = report.recommended_ram_mb {
        println!("  RAM preset: {ram} MiB (saved to instance.json)");
    }
    if !report.missing_files.is_empty() {
        crate::warn_msg!(
            "{} file(s) could not be downloaded automatically (see versions/{}/MISSING_FILES.txt):",
            report.missing_files.len(),
            report.id
        );
        for item in report.missing_files.iter().take(10) {
            println!(
                "  - {} -> {}/  {}",
                item.file_name.as_deref().unwrap_or("(unknown)"),
                item.target_dir,
                item.url
            );
        }
        if report.missing_files.len() > 10 {
            println!("  ... and {} more", report.missing_files.len() - 10);
        }
        crate::info!(
            "After downloading them manually, run: hot-rs-launcher import <file> -v {}",
            report.id
        );
    }

    if let Some(loader) = report.loader.as_deref() {
        if !install_loader
            && crate::instance::loader_profile_path(game_dir, loader, &report.id).is_none()
        {
            let version_flag = report
                .loader_version
                .as_deref()
                .map(|version| format!(" --loader-version {version}"))
                .unwrap_or_default();
            crate::info!(
                "Install the loader with: hot-rs-launcher install-{} -v {}{}",
                loader,
                report.base,
                version_flag
            );
        }
    }
    crate::info!("Launch with: hot-rs-launcher play -v {}", report.id);
}

fn cmd_import(
    game_dir: &std::path::Path,
    raw_inputs: &[String],
    options: asset_import::AssetImportOptions,
    dry_run: bool,
    json_output: bool,
) {
    let mut paths: Vec<PathBuf> = Vec::new();
    for raw in raw_inputs {
        let parsed = asset_import::parse_dropped_paths(raw);
        if parsed.is_empty() {
            paths.push(PathBuf::from(raw));
        } else {
            for p in parsed {
                if !paths.contains(&p) {
                    paths.push(p);
                }
            }
        }
    }

    let detected: Vec<asset_import::DetectedAsset> = paths
        .iter()
        .map(|p| asset_import::inspect_asset(p))
        .collect();

    if dry_run {
        if json_output {
            println!("{}", serde_json::to_string_pretty(&detected).unwrap());
            return;
        }
        crate::log::header("Inspect Dropped Assets (Dry Run)");
        for asset in &detected {
            println!(
                "  [{}] {} — {}",
                asset.kind.badge(),
                asset.display_name,
                asset.detail_line(false)
            );
            println!("      path: {}", asset.path.display());
        }
        return;
    }

    if !json_output {
        crate::log::header("Import Assets");
    }
    let mut outcomes = Vec::new();
    let mut errors = Vec::new();
    let multi = detected.len() > 1;
    for asset in &detected {
        let mut item_opts = options.clone();
        if multi {
            // Do not apply a single --name to every file in a multi-file drop.
            item_opts.name = None;
        }
        if !json_output {
            crate::info!(
                "[{}] {} ({})",
                asset.kind.badge(),
                asset.display_name,
                asset.detail_line(false)
            );
        }
        match asset_import::import_detected_asset(game_dir, asset, &item_opts) {
            Ok(outcome) => {
                if !json_output {
                    crate::success!("{}", outcome.summary);
                    if let Some(loader) = outcome.loader_installed.as_deref() {
                        crate::success!("Loader installed: {loader}");
                    }
                    if let Some(err) = outcome.loader_error.as_deref() {
                        crate::warn_msg!("Loader install failed: {err}");
                    }
                    if !outcome.missing_files.is_empty() {
                        crate::warn_msg!(
                            "{} file(s) need manual download (see versions/{}/MISSING_FILES.txt)",
                            outcome.missing_files.len(),
                            outcome.target_instance
                        );
                    }
                }
                outcomes.push(outcome);
            }
            Err(error) => {
                if !json_output {
                    crate::error_msg!("{}: {error}", asset.display_name);
                }
                errors.push(format!("{}: {error}", asset.display_name));
            }
        }
    }

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": errors.is_empty(),
                "imported": outcomes,
                "errors": errors,
            }))
            .unwrap()
        );
        if !errors.is_empty() {
            std::process::exit(1);
        }
        return;
    }

    if !errors.is_empty() {
        crate::die!(format!(
            "{} of {} asset(s) failed to import.",
            errors.len(),
            detected.len()
        ));
    }
}

fn cmd_update_mods(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    loader: Option<String>,
    apply: bool,
    include_disabled: bool,
) {
    let mc_version = resolve_mc_version(mc_version, game_dir);
    let loader = loader.or_else(|| {
        InstanceManager::new(game_dir)
            .loaders(&mc_version)
            .first()
            .cloned()
    });
    crate::log::header(&format!(
        "Mod Updates for {} ({})",
        mc_version,
        loader.as_deref().unwrap_or("auto")
    ));
    let check = crate::update::check(game_dir, &mc_version, loader.as_deref(), include_disabled)
        .unwrap_or_else(|e| crate::die!(format!("Update check failed: {e}")));

    if check.updates.is_empty() {
        crate::success!(
            "All {} known mods are up to date ({} not on Modrinth).",
            check.up_to_date,
            check.unknown
        );
        return;
    }
    for entry in &check.updates {
        println!(
            "  {:<34} {:<14} -> {:<14} {}",
            entry.project, entry.current, entry.latest, entry.filename
        );
    }
    crate::info!(
        "{} update(s); {} up to date; {} not identified by Modrinth.",
        check.updates.len(),
        check.up_to_date,
        check.unknown
    );

    if apply {
        crate::log::header("Applying Updates");
        for entry in &check.updates {
            match crate::update::apply(game_dir, &mc_version, entry) {
                Ok(path) => crate::success!(
                    "{} -> {}",
                    entry.project,
                    path.file_name().unwrap_or_default().to_string_lossy()
                ),
                Err(error) => {
                    crate::error_msg!("Failed to update {}: {}", entry.project, error);
                }
            }
        }
    } else {
        crate::info!(
            "Apply with: hot-rs-launcher update-mods -v {} --apply",
            mc_version
        );
    }
}

fn cmd_diagnose(game_dir: &std::path::Path, id: Option<String>, json: bool) {
    let id = id.unwrap_or_else(|| {
        let installed = ModManager::list_installed_versions(game_dir);
        installed.last().cloned().unwrap_or_else(|| {
            crate::die!(
                "Specify an instance with -v <id>.",
                "Example: hot-rs-launcher diagnose -v 1.21.4"
            )
        })
    });
    let diagnosis = crate::diagnose::analyze_instance(game_dir, &id);
    if json {
        let value = match &diagnosis {
            Some(diagnosis) => serde_json::json!({
                "instance": id,
                "source": diagnosis.source,
                "findings": diagnosis.findings.iter().map(|finding| serde_json::json!({
                    "severity": match finding.severity {
                        crate::diagnose::Severity::Info => "info",
                        crate::diagnose::Severity::Warn => "warn",
                        crate::diagnose::Severity::Error => "error",
                    },
                    "title": finding.title,
                    "title_en": finding.title_en,
                    "detail": finding.detail,
                    "hint": finding.hint,
                    "hint_en": finding.hint_en,
                })).collect::<Vec<_>>(),
                "excerpt": diagnosis.excerpt,
            }),
            None => serde_json::json!({
                "instance": id,
                "source": null,
                "findings": [],
                "excerpt": [],
            }),
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    crate::log::header(&format!("Diagnose {}", id));
    match diagnosis {
        Some(diagnosis) => print!("{}", crate::diagnose::render(&diagnosis)),
        None => {
            crate::warn_msg!("No crash report or logs/latest.log found for '{}'.", id);
            crate::info!("Launch the instance once, then run diagnose again.");
        }
    }
}

fn cmd_doctor(game_dir: &std::path::Path, json: bool) {
    let report = maintenance::doctor(game_dir);
    if json {
        let value = serde_json::json!({
            "ok": report.failures() == 0,
            "failures": report.failures(),
            "warnings": report.warnings(),
            "checks": report.checks.iter().map(|check| serde_json::json!({
                "name": check.name,
                "status": check.status.as_str(),
                "detail": check.detail,
                "hint": check.hint,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        if report.failures() > 0 {
            std::process::exit(1);
        }
        return;
    }
    crate::log::header("Environment Check");
    for check in &report.checks {
        let color = match check.status {
            maintenance::Status::Ok => "\x1b[92m",
            maintenance::Status::Warn => "\x1b[93m",
            maintenance::Status::Fail => "\x1b[91m",
            maintenance::Status::Skip => "\x1b[90m",
        };
        println!(
            "  {} {:<22} {}",
            crate::log::clr(color, &format!("[{}]", check.status.label())),
            check.name,
            check.detail
        );
        if let Some(hint) = &check.hint {
            println!("       {} {}", crate::log::clr("\x1b[90m", "→"), hint);
        }
    }
    println!();
    if report.failures() > 0 {
        crate::warn_msg!(
            "{} failure(s), {} warning(s).",
            report.failures(),
            report.warnings()
        );
        std::process::exit(1);
    }
    crate::success!(
        "{} check(s) passed, {} warning(s).",
        report.checks.len(),
        report.warnings()
    );
}

fn cmd_prune(game_dir: &std::path::Path, json: bool, apply: bool) {
    let plan = maintenance::plan_prune(game_dir)
        .unwrap_or_else(|e| crate::die!(format!("Prune scan failed: {e}")));
    if !plan.unreadable.is_empty() {
        crate::die!(format!(
            "Refusing to prune: {} instance(s) have unreadable metadata ({}). \
             Repair them first; deleting libraries they might use could break launching.",
            plan.unreadable.len(),
            plan.unreadable.join(", ")
        ));
    }
    let outcome = if apply {
        Some(
            maintenance::apply_prune(&plan)
                .unwrap_or_else(|e| crate::die!(format!("Prune failed: {e}"))),
        )
    } else {
        None
    };
    if json {
        let value = serde_json::json!({
            "applied": apply,
            "reclaimable": plan.bytes,
            "libraries": plan.libraries,
            "assets": plan.assets,
            "deleted": outcome.map(|(deleted, _)| deleted),
            "freed": outcome.map(|(_, bytes)| bytes),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    crate::log::header("Prune Unused Cache");
    if plan.is_empty() {
        crate::success!("Nothing to prune: every cached library and asset is referenced.");
        return;
    }
    println!("  Libraries:   {} file(s)", plan.libraries.len());
    println!("  Assets:      {} file(s)", plan.assets.len());
    println!("  Reclaimable: {}", format_size(plan.bytes));
    if let Some((deleted, bytes)) = outcome {
        crate::success!("Deleted {} file(s), freed {}.", deleted, format_size(bytes));
    } else {
        crate::info!("Dry run: nothing was deleted. Re-run with --yes to clean up.");
    }
}

fn cmd_repair(
    launcher: &mut MinecraftLauncher,
    game_dir: &std::path::Path,
    json: bool,
    deep: bool,
    apply: bool,
) {
    let health = maintenance::inspect_instances(game_dir, deep);
    let broken: Vec<&maintenance::InstanceHealth> =
        health.iter().filter(|item| !item.healthy()).collect();
    let mut repaired = Vec::new();
    let mut failed = Vec::new();
    if apply {
        for item in &broken {
            crate::info!("Repairing {}...", item.id);
            match launcher.download_version(Some(&item.id), false) {
                Ok(_) => repaired.push(item.id.clone()),
                Err(error) => failed.push(format!("{}: {error}", item.id)),
            }
        }
        crate::verify::flush();
    }
    if json {
        let value = serde_json::json!({
            "checked": health.len(),
            "apply": apply,
            "instances": health.iter().map(|item| serde_json::json!({
                "id": item.id,
                "healthy": item.healthy(),
                "issues": item.issues,
            })).collect::<Vec<_>>(),
            "repaired": repaired,
            "failed": failed,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        if !failed.is_empty() {
            std::process::exit(1);
        }
        return;
    }
    crate::log::header("Repair Instances");
    if health.is_empty() {
        crate::warn_msg!("No instances installed; nothing to check.");
        return;
    }
    for item in &health {
        if item.healthy() {
            println!("  [OK]   {}", item.id);
        } else {
            println!("  [FAIL] {}", item.id);
            for issue in &item.issues {
                println!("         - {issue}");
            }
        }
    }
    if broken.is_empty() {
        crate::success!("All {} instance(s) are complete.", health.len());
        return;
    }
    if !apply {
        crate::info!(
            "Dry run: {} instance(s) need repair. Re-run with --yes to download missing files.",
            broken.len()
        );
        return;
    }
    if failed.is_empty() {
        crate::success!("Repaired {} instance(s).", repaired.len());
    } else {
        crate::error_msg!(
            "{} instance(s) repaired, {} failed: {}",
            repaired.len(),
            failed.len(),
            failed.join("; ")
        );
        std::process::exit(1);
    }
}

struct InstanceConfigPatch {
    reset: bool,
    ram_mb: Option<u32>,
    java: Option<String>,
    gc: Option<String>,
    jvm_args: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    fullscreen: Option<bool>,
    server: Option<String>,
    notes: Option<String>,
}

impl InstanceConfigPatch {
    fn is_write(&self) -> bool {
        self.reset
            || self.ram_mb.is_some()
            || self.java.is_some()
            || self.gc.is_some()
            || self.jvm_args.is_some()
            || self.width.is_some()
            || self.height.is_some()
            || self.fullscreen.is_some()
            || self.server.is_some()
            || self.notes.is_some()
    }
}

fn cmd_instance_config(
    game_dir: &std::path::Path,
    id: &str,
    patch: InstanceConfigPatch,
    json: bool,
) {
    let manager = InstanceManager::new(game_dir);
    let dir = manager
        .instance_dir(id)
        .unwrap_or_else(|e| crate::die!(e.to_string()));
    if !dir.join(format!("{id}.json")).is_file() {
        crate::die!(format!("Instance '{id}' is not installed."));
    }
    let mut marker = crate::instance::InstanceMarker::read(&dir).unwrap_or_default();
    let wrote = patch.is_write();
    if wrote {
        if patch.reset {
            marker.clear_overrides();
        }
        if let Some(ram) = patch.ram_mb {
            marker.ram_mb = Some(ram);
        }
        if let Some(java) = patch.java {
            let trimmed = java.trim().to_string();
            marker.java = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };
        }
        if let Some(gc) = patch.gc {
            marker.gc = if gc == "auto" { None } else { Some(gc) };
        }
        if let Some(jvm) = patch.jvm_args {
            let trimmed = jvm.trim().to_string();
            marker.jvm_args = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };
        }
        if let Some(w) = patch.width {
            marker.width = Some(w);
        }
        if let Some(h) = patch.height {
            marker.height = Some(h);
        }
        if let Some(full) = patch.fullscreen {
            marker.fullscreen = Some(full);
        }
        if let Some(srv) = patch.server {
            let trimmed = srv.trim().to_string();
            marker.server = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };
        }
        if let Some(notes) = patch.notes {
            let trimmed = notes.trim().to_string();
            marker.notes = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };
        }
        marker
            .write(&dir)
            .unwrap_or_else(|e| crate::die!(format!("Cannot save instance config: {e}")));
    }

    if json {
        let value = serde_json::json!({
            "id": id,
            "base": marker.base.as_deref().unwrap_or(id),
            "has_overrides": marker.has_overrides(),
            "ram_mb": marker.ram_mb,
            "java": marker.java,
            "gc": marker.gc,
            "jvm_args": marker.jvm_args,
            "width": marker.width,
            "height": marker.height,
            "fullscreen": marker.fullscreen,
            "server": marker.server,
            "notes": marker.notes,
            "play_time_secs": marker.play_time_secs,
            "launch_count": marker.launch_count,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }

    crate::log::header(&format!("Instance Config · {id}"));
    if wrote {
        crate::success!("Saved per-instance settings to versions/{id}/instance.json");
    }
    let show = |label: &str, value: String| println!("  {:<14} {}", label, value);
    show(
        "RAM:",
        marker
            .ram_mb
            .map(|m| format!("{m} MB"))
            .unwrap_or_else(|| "global default".into()),
    );
    show(
        "Java:",
        marker
            .java
            .clone()
            .unwrap_or_else(|| "global / auto".into()),
    );
    show(
        "GC preset:",
        marker.gc.clone().unwrap_or_else(|| "global default".into()),
    );
    show(
        "JVM args:",
        marker
            .jvm_args
            .clone()
            .unwrap_or_else(|| "global default".into()),
    );
    show(
        "Window:",
        match (marker.width, marker.height) {
            (Some(w), Some(h)) => format!("{w}x{h}"),
            (Some(w), None) => format!("{w}x?"),
            (None, Some(h)) => format!("?x{h}"),
            (None, None) => "global default".into(),
        },
    );
    show(
        "Fullscreen:",
        marker
            .fullscreen
            .map(|b| if b { "on" } else { "off" }.into())
            .unwrap_or_else(|| "global default".into()),
    );
    show(
        "Server:",
        marker.server.clone().unwrap_or_else(|| "none".into()),
    );
    if let Some(ref notes) = marker.notes {
        show("Notes:", notes.clone());
    }
    show(
        "Telemetry:",
        format!(
            "{} launch(es) · {}",
            marker.launch_count,
            crate::tui::theme::format_duration(std::time::Duration::from_secs(
                marker.play_time_secs
            ))
        ),
    );
}

fn cmd_speedtest(json: bool) {
    if !json {
        crate::log::header("Download Source Speedtest");
        crate::info!("Probing Mojang Official and BMCLAPI concurrently...");
    }
    let (results, recommended) = http::benchmark_sources();
    if json {
        let value = serde_json::json!({
            "recommended": recommended,
            "sources": results.iter().map(|entry| serde_json::json!({
                "id": entry.id,
                "name": entry.name,
                "url": entry.url,
                "latency_ms": entry.latency_ms,
                "bytes": entry.bytes,
                "speed_bps": entry.speed_bps,
                "error": entry.error,
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    for entry in &results {
        match (&entry.error, entry.latency_ms) {
            (None, Some(ms)) => {
                println!(
                    "  [OK]   {:<18} {:>5} ms   {:>10}/s   ({})",
                    entry.name,
                    ms,
                    crate::tui::theme::format_bytes(entry.speed_bps as u64),
                    crate::tui::theme::format_bytes(entry.bytes)
                );
            }
            (Some(err), _) => {
                println!("  [FAIL] {:<18} {}", entry.name, err);
            }
            _ => {
                println!("  [WARN] {:<18} no response", entry.name);
            }
        }
    }
    println!();
    crate::success!("Recommended source: --{recommended} (or auto)");
}

fn cmd_ping(address: Option<&str>, json: bool) {
    let addr = address.unwrap_or_else(|| {
        crate::die!(
            "Provide a Minecraft server address to ping.",
            "Example: hot-rs-launcher ping mc.hypixel.net"
        )
    });
    let status = crate::ping::ping_server(addr, std::time::Duration::from_secs(6))
        .unwrap_or_else(|e| crate::die!(format!("Ping failed: {e}")));
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&status).unwrap_or_default()
        );
        return;
    }
    crate::log::header(&format!("Server Status · {}:{}", status.host, status.port));
    println!(
        "  Version:  {} (protocol {})",
        status.version_name, status.protocol
    );
    println!(
        "  Players:  {} / {}",
        status.players_online, status.players_max
    );
    println!("  Latency:  {} ms", status.latency_ms);
    if !status.motd.is_empty() {
        println!("  MOTD:     {}", status.motd);
    }
    if !status.sample_players.is_empty() {
        println!("  Online:   {}", status.sample_players.join(", "));
    }
}

fn cmd_servers(game_dir: &std::path::Path, mc_version: Option<String>, do_ping: bool, json: bool) {
    let instance = mc_version.or_else(|| {
        ModManager::list_installed_versions(game_dir)
            .last()
            .cloned()
    });
    let list = servers::list_all_servers(game_dir, instance.as_deref());
    if do_ping {
        let probed = servers::ping_servers(&list, std::time::Duration::from_secs(5));
        if json {
            let online = probed.iter().filter(|e| e.status.is_some()).count();
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "instance": instance,
                    "total": probed.len(),
                    "online": online,
                    "servers": probed,
                }))
                .unwrap_or_default()
            );
            return;
        }
        crate::log::header("Saved Servers · Live Status");
        if probed.is_empty() {
            crate::warn_msg!("No saved servers found.");
            crate::info!("Add one: hot-rs-launcher add-server mc.example.com --name Survival");
            return;
        }
        for entry in &probed {
            if let Some(ref st) = entry.status {
                println!(
                    "  [OK]   {:<20} {:<26} {:>4} ms  {:>3}/{:<4}  {}  [{}]",
                    crate::tui::theme::truncate_chars(&entry.name, 20),
                    crate::tui::theme::truncate_chars(&entry.address, 26),
                    st.latency_ms,
                    st.players_online,
                    st.players_max,
                    crate::tui::theme::truncate_chars(&st.version_name, 18),
                    entry.source
                );
                if !st.motd.is_empty() {
                    println!(
                        "         {}",
                        crate::tui::theme::truncate_chars(&st.motd, 72)
                    );
                }
            } else {
                println!(
                    "  [FAIL] {:<20} {:<26} {}  [{}]",
                    crate::tui::theme::truncate_chars(&entry.name, 20),
                    crate::tui::theme::truncate_chars(&entry.address, 26),
                    entry.error.as_deref().unwrap_or("unreachable"),
                    entry.source
                );
            }
        }
        return;
    }

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "instance": instance,
                "total": list.len(),
                "servers": list,
            }))
            .unwrap_or_default()
        );
        return;
    }
    crate::log::header("Saved Servers");
    if list.is_empty() {
        crate::warn_msg!("No saved servers found.");
        crate::info!("Add one: hot-rs-launcher add-server mc.example.com --name Survival");
        return;
    }
    for server in &list {
        println!(
            "  {:<24} {:<30} [{}]",
            crate::tui::theme::truncate_chars(&server.name, 24),
            crate::tui::theme::truncate_chars(&server.address, 30),
            server.source
        );
    }
    crate::info!("Probe all concurrently: hot-rs-launcher servers --ping");
}

fn cmd_add_server(
    game_dir: &std::path::Path,
    address: Option<&str>,
    name: Option<&str>,
    json: bool,
) {
    let addr = address.unwrap_or_else(|| {
        crate::die!(
            "Provide a Minecraft server address to save.",
            "Example: hot-rs-launcher add-server mc.example.com:25565 --name Survival"
        )
    });
    let saved = servers::add_bookmark(game_dir, addr, name)
        .unwrap_or_else(|e| crate::die!(format!("Cannot save server: {e}")));
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&saved).unwrap_or_default()
        );
        return;
    }
    crate::success!("Saved server '{}' ({})", saved.name, saved.address);
}

fn cmd_remove_server(game_dir: &std::path::Path, query: Option<&str>, json: bool) {
    let target = query.unwrap_or_else(|| {
        crate::die!(
            "Provide the server name or address to remove.",
            "Example: hot-rs-launcher remove-server Survival"
        )
    });
    let removed = servers::remove_bookmark(game_dir, target)
        .unwrap_or_else(|e| crate::die!(format!("Cannot remove server: {e}")));
    match removed {
        Some(server) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "removed": true,
                        "server": server,
                    }))
                    .unwrap_or_default()
                );
                return;
            }
            crate::success!("Removed server '{}' ({})", server.name, server.address);
        }
        None => crate::die!(format!("No saved server matching '{target}'")),
    }
}

#[allow(clippy::too_many_arguments)]
fn cmd_logs(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    lines: usize,
    errors_only: bool,
    filter: Option<&str>,
    crash: bool,
    follow: bool,
    json: bool,
) {
    let instance = resolve_mc_version_quiet(mc_version, game_dir, json);
    let Some(snapshot) =
        diagnose::read_instance_log(game_dir, &instance, lines, errors_only, filter, crash)
    else {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "instance": instance,
                    "found": false,
                    "lines": [],
                }))
                .unwrap_or_default()
            );
            return;
        }
        crate::warn_msg!("No game logs or crash reports found for '{instance}'.");
        return;
    };

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "instance": instance,
                "found": true,
                "path": snapshot.path,
                "total_lines": snapshot.total_lines,
                "error_count": snapshot.error_count,
                "warn_count": snapshot.warn_count,
                "lines": snapshot.lines,
            }))
            .unwrap_or_default()
        );
        return;
    }

    crate::log::header(&format!(
        "Logs · {} ({} errors, {} warnings)",
        instance, snapshot.error_count, snapshot.warn_count
    ));
    println!("  File: {}\n", snapshot.path.display());
    for line in &snapshot.lines {
        if diagnose::is_error_log_line(line) {
            println!("{}", crate::log::clr("\x1b[91m", line));
        } else if diagnose::is_warn_log_line(line) {
            println!("{}", crate::log::clr("\x1b[93m", line));
        } else {
            println!("{line}");
        }
    }

    if follow {
        use std::io::{BufRead, BufReader, Seek, SeekFrom};
        let Ok(mut file) = std::fs::File::open(&snapshot.path) else {
            return;
        };
        let mut pos = file.metadata().map(|m| m.len()).unwrap_or(0);
        let _ = file.seek(SeekFrom::Start(pos));
        let filter_lower = filter
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());
        crate::info!("Following {} (Ctrl+C to stop)...", snapshot.path.display());
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let cur_len = std::fs::metadata(&snapshot.path)
                .map(|m| m.len())
                .unwrap_or(0);
            if cur_len < pos {
                pos = 0;
                if let Ok(reopened) = std::fs::File::open(&snapshot.path) {
                    file = reopened;
                }
            }
            if cur_len == pos {
                continue;
            }
            let _ = file.seek(SeekFrom::Start(pos));
            let mut reader = BufReader::new(&file);
            let mut buf = String::new();
            while reader.read_line(&mut buf).unwrap_or(0) > 0 {
                pos += buf.len() as u64;
                let trimmed = buf.trim_end_matches(['\r', '\n']);
                let err = diagnose::is_error_log_line(trimmed);
                let warn = diagnose::is_warn_log_line(trimmed);
                let show = (!errors_only || err || warn)
                    && filter_lower
                        .as_deref()
                        .is_none_or(|needle| trimmed.to_ascii_lowercase().contains(needle));
                if show {
                    if err {
                        println!("{}", crate::log::clr("\x1b[91m", trimmed));
                    } else if warn {
                        println!("{}", crate::log::clr("\x1b[93m", trimmed));
                    } else {
                        println!("{trimmed}");
                    }
                }
                buf.clear();
            }
        }
    }
}

fn cmd_options(
    game_dir: &std::path::Path,
    mc_version: Option<String>,
    raw_pairs: &[String],
    preset: Option<&str>,
    filter: Option<&str>,
    json: bool,
) {
    let instance = resolve_mc_version_quiet(mc_version, game_dir, json);
    let manager = ContentManager::new(game_dir);
    let mut updated = 0usize;

    if let Some(preset_name) = preset {
        let applied = manager
            .apply_options_preset(&instance, preset_name)
            .unwrap_or_else(|e| crate::die!(format!("Cannot apply preset: {e}")));
        updated += applied.len();
    }

    if !raw_pairs.is_empty() {
        let mut pairs = Vec::with_capacity(raw_pairs.len());
        for entry in raw_pairs {
            let Some((key, val)) = entry.split_once('=').or_else(|| entry.split_once(':')) else {
                crate::die!(format!(
                    "Invalid option '{entry}'. Expected key=value (e.g. renderDistance=16)."
                ));
            };
            pairs.push((key.trim().to_string(), val.trim().to_string()));
        }
        updated += manager
            .set_game_options(&instance, &pairs)
            .unwrap_or_else(|e| crate::die!(format!("Cannot update options.txt: {e}")));
    }

    let options = manager
        .read_game_options(&instance)
        .unwrap_or_else(|e| crate::die!(format!("Cannot read options.txt: {e}")));
    let filter_lower = filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let filtered: std::collections::BTreeMap<String, String> = options
        .iter()
        .filter(|(k, v)| {
            filter_lower.as_deref().is_none_or(|needle| {
                k.to_ascii_lowercase().contains(needle) || v.to_ascii_lowercase().contains(needle)
            })
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "instance": instance,
                "updated": updated,
                "preset": preset,
                "total": filtered.len(),
                "options": filtered,
            }))
            .unwrap_or_default()
        );
        return;
    }

    crate::log::header(&format!("Minecraft Options · {instance}"));
    if updated > 0 {
        crate::success!("Updated {updated} option(s) in versions/{instance}/options.txt");
    }
    if filtered.is_empty() {
        crate::warn_msg!("No options found (start Minecraft once or pass key=value / --preset).");
        return;
    }
    if filter_lower.is_none() && raw_pairs.is_empty() && preset.is_none() {
        // Show curated key settings first when unfiltered for clean readability.
        const KEY_FIELDS: &[&str] = &[
            "lang",
            "renderDistance",
            "simulationDistance",
            "maxFps",
            "fov",
            "gamma",
            "graphicsMode",
            "fullscreen",
            "guiScale",
            "enableVsync",
            "particles",
            "renderClouds",
            "resourcePacks",
            "shaderPack",
        ];
        let mut shown = 0usize;
        for &key in KEY_FIELDS {
            if let Some(val) = filtered.get(key) {
                println!("  {:<22} {}", key, val);
                shown += 1;
            }
        }
        if shown == 0 {
            for (k, v) in filtered.iter().take(25) {
                println!("  {:<22} {}", k, v);
            }
        }
        crate::info!(
            "Showing {}/{} options (use --filter <key> or --json for all; pass key=value or --preset performance|balanced|quality to edit).",
            shown.max(filtered.len().min(25)),
            filtered.len()
        );
    } else {
        for (k, v) in &filtered {
            println!("  {:<24} {}", k, v);
        }
        crate::info!("{} option(s) matched.", filtered.len());
    }
}

fn cmd_stats(game_dir: &std::path::Path, json: bool) {
    let stats = maintenance::collect_disk_stats(game_dir);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&stats).unwrap_or_default()
        );
        return;
    }
    crate::log::header("Disk Usage & Playtime Summary");
    let total = stats.total_bytes.max(1) as f64;
    for (label, bytes) in [
        ("Instances (versions/)", stats.versions_bytes),
        ("Libraries", stats.libraries_bytes),
        ("Assets", stats.assets_bytes),
        ("Java runtimes", stats.java_bytes),
        ("Natives", stats.natives_bytes),
        ("Backups", stats.backups_bytes),
        ("Modpacks", stats.modpacks_bytes),
    ] {
        let pct = bytes as f64 / total * 100.0;
        println!(
            "  {:<24} {:>10}  ({:>5.1}%)",
            label,
            format_size(bytes),
            pct
        );
    }
    println!("  {}", "─".repeat(46));
    println!(
        "  {:<24} {:>10}  · {} instance(s) · {} mod(s)",
        "Total",
        format_size(stats.total_bytes),
        stats.instances.len(),
        stats.total_mods
    );
    println!(
        "  {:<24} {} across {} launch(es)",
        "Playtime",
        crate::tui::theme::format_playtime(stats.total_play_time_secs, false),
        stats.total_launches
    );
    if !stats.instances.is_empty() {
        println!();
        for inst in &stats.instances {
            let loaders = if inst.loaders.is_empty() {
                "vanilla".to_string()
            } else {
                inst.loaders.join("+")
            };
            println!(
                "  {:<24} {:>9} (saves {:>7})  {:<12}  {} mods  {}",
                crate::tui::theme::truncate_chars(&inst.id, 24),
                format_size(inst.total_bytes),
                format_size(inst.saves_bytes),
                loaders,
                inst.mods_enabled + inst.mods_disabled,
                crate::tui::theme::format_playtime(inst.play_time_secs, false)
            );
        }
    }
}

fn prompt_line(prompt: &str, default: &str) -> String {
    use std::io::Write;
    if default.is_empty() {
        print!("  {prompt}: ");
    } else {
        print!("  {prompt} [{default}]: ");
    }
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return default.to_string();
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        default.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Interactive CLI-only guided setup wizard for first-time users.
fn cmd_wizard(
    launcher: &mut MinecraftLauncher,
    game_dir: &std::path::Path,
    setup_lang: Option<tui::i18n::Lang>,
) {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        crate::die!(
            "The setup wizard requires an interactive terminal.",
            "  For scripts/CI, run 'offline <name>', 'download -v <ver>', and 'play' directly."
        );
    }
    crate::log::header("Hot-RS-Launcher · Interactive CLI Quickstart");
    println!("  Game directory: {}", game_dir.display());
    let host_ram = util::system_memory_mb();
    let rec_ram = util::recommended_ram_mb();
    if let Some(mem) = host_ram {
        println!(
            "  System memory:  {:.1} GiB  -> recommended -Xmx: {} MB",
            mem as f64 / 1024.0,
            rec_ram
        );
    }
    println!();

    // Step 1: Experience mode & mirror
    let mode_choice = prompt_line("Experience mode (guided / standard / expert)", "guided");
    let ux_mode = match mode_choice.to_ascii_lowercase().as_str() {
        "expert" | "pro" => "expert",
        "standard" | "normal" => "standard",
        _ => "guided",
    };

    let run_bench = prompt_line("Run mirror speedtest (Official vs BMCLAPI)? (y/N)", "n");
    let mut source_str = "auto".to_string();
    if run_bench.eq_ignore_ascii_case("y") || run_bench.eq_ignore_ascii_case("yes") {
        let (results, rec) = http::benchmark_sources();
        for entry in &results {
            if let Some(ms) = entry.latency_ms {
                println!(
                    "    {:<16} {:>4} ms  {}/s",
                    entry.name,
                    ms,
                    crate::tui::theme::format_bytes(entry.speed_bps as u64)
                );
            }
        }
        source_str = prompt_line("Download source (auto / official / bmcl)", rec);
    } else {
        source_str = prompt_line("Download source (auto / official / bmcl)", &source_str);
    }
    let source_mode = match source_str.to_ascii_lowercase().as_str() {
        "official" => SourceMode::Official,
        "bmcl" | "bmclapi" => SourceMode::BmclApi,
        _ => SourceMode::Auto,
    };
    http::set_source_mode(source_mode);

    // Step 2: account creation is always explicit, including offline mode.
    let cfg_path = tui::config::Settings::path(game_dir);
    let (mut settings, _) = tui::config::Settings::load(&cfg_path);
    let lang = setup_lang.unwrap_or_else(|| tui::i18n::Lang::from_code(&settings.language));
    if launcher.accounts.get_default().is_none() {
        println!();
        let choice=prompt_line(lang.pick(
            "Account setup: [1] Offline username, [2] Microsoft browser, [3] Skip, [4] Browser (manual redirect), [5] Client ID only",
            "设置账号：[1] 离线档案 [2] 微软浏览器 [3] 跳过 [4] 浏览器（手动回调） [5] 仅配置客户端 ID"),"3");
        match choice.as_str() {
            "1" => {
                println!(
                    "{}",
                    lang.pick(
                        "Local play only. No Microsoft ownership or online identity.",
                        "仅供本地游玩，不授予正版权益或在线身份。"
                    )
                );
                let name = prompt_line(
                    lang.pick(
                        "Offline username (1-16 ASCII chars)",
                        "离线名称（1 到 16 位英文字母、数字或下划线）",
                    ),
                    "Steve",
                );
                cmd_offline(launcher, &name);
            }
            "2" | "4" => {
                let configured = auth::client::Client::load(game_dir).valid();
                if configured
                    || (ms_setup::wizard_client(game_dir, lang)
                        && prompt_line(
                            lang.pick(
                                "Start Microsoft sign-in now? (y/N)",
                                "现在发起 Microsoft 登录？(y/N)",
                            ),
                            "n",
                        )
                        .eq_ignore_ascii_case("y"))
                {
                    cmd_login(launcher, choice == "4");
                }
            }
            "5" => {
                ms_setup::wizard_client(game_dir, lang);
            }
            _ => crate::info!(
                "{}",
                lang.pick("Skipped account setup.", "已跳过账号设置。")
            ),
        }
    } else {
        crate::success!(
            "{}",
            lang.pick(
                "Account already configured. Use microsoft-client to manage the application ID.",
                "已有账号。可用 microsoft-client 管理应用 ID。"
            )
        );
    }

    // Step 3: RAM & settings persistence
    println!();
    let ram_input = prompt_line("Memory allocation (-Xmx, e.g. 4G)", &format!("{rec_ram}M"));
    let chosen_ram = parse_ram(&ram_input).unwrap_or(rec_ram);

    settings.ram_mb = chosen_ram;
    settings.set_source_mode(source_mode);
    settings.ux_mode = ux_mode.into();
    settings.normalize();
    let _ = settings.save(&cfg_path);

    // Step 4: Download Minecraft version + optional loader
    println!();
    let dl_choice = prompt_line(
        "Download a Minecraft version now? (version id or 'latest' / 'skip')",
        "skip",
    );
    if !dl_choice.eq_ignore_ascii_case("skip") && !dl_choice.is_empty() {
        let (resolved, _) = launcher
            .download_version(Some(&dl_choice), false)
            .unwrap_or_else(|e| crate::die!(format!("Download failed: {e}")));
        settings.active_version = Some(resolved.clone());
        let _ = settings.save(&cfg_path);

        let loader_choice = prompt_line(
            "Install a mod loader? (none / fabric / quilt / neoforge / forge)",
            "none",
        );
        match loader_choice.to_ascii_lowercase().as_str() {
            "fabric" => cmd_install_fabric(game_dir, Some(resolved.clone()), None),
            "quilt" => cmd_install_quilt(game_dir, Some(resolved.clone()), None),
            "neoforge" => cmd_install_neoforge(game_dir, Some(resolved.clone()), None, None),
            "forge" => cmd_install_forge(game_dir, Some(resolved.clone()), None, None),
            _ => {}
        }
    }

    println!();
    crate::success!("Setup complete! Next steps:");
    println!("  hot-rs-launcher play      # Launch directly from CLI");
    println!("  hot-rs-launcher tui       # Open the modern terminal UI");
    println!("  hot-rs-launcher doctor    # Check environment health");
}

fn cmd_backup(game_dir: &std::path::Path, id: &str, with_mods: bool) {
    let manager = InstanceManager::new(game_dir);
    crate::log::header(&format!("Backup {}", id));
    let path = manager
        .backup(id, with_mods)
        .unwrap_or_else(|e| crate::die!(format!("Backup failed: {e}")));
    let size = path.metadata().map(|meta| meta.len()).unwrap_or(0);
    crate::success!("Backup: {} ({})", path.display(), format_size(size));
    crate::info!(
        "Restore with: hot-rs-launcher restore-backup '{}'",
        path.display()
    );
}

fn cmd_list_backups(game_dir: &std::path::Path, json: bool) {
    let manager = InstanceManager::new(game_dir);
    let backups = manager.list_backups();
    if json {
        let value = serde_json::json!({
            "directory": manager.game_dir.join("backups"),
            "total": backups.len(),
            "backups": backups.iter().map(|(path, size, modified)| serde_json::json!({
                "name": path.file_name().map(|name| name.to_string_lossy().to_string()),
                "path": path,
                "size": size,
                "created": modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map(|age| age.as_secs()),
            })).collect::<Vec<_>>(),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).unwrap_or_default()
        );
        return;
    }
    crate::log::header("Backups");
    if backups.is_empty() {
        crate::warn_msg!("No backups yet.");
        crate::info!("Create one with: hot-rs-launcher backup -v <id>");
        return;
    }
    for (path, size, modified) in &backups {
        let age = modified
            .and_then(|time| SystemTime::now().duration_since(time).ok())
            .map(|elapsed| format!("{} ago", crate::tui::theme::format_duration(elapsed)))
            .unwrap_or_default();
        println!(
            "  {:<54} {:>9}  {}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            format_size(*size),
            age
        );
    }
    crate::info!(
        "{} backup(s) in {}",
        backups.len(),
        manager.game_dir.join("backups").display()
    );
}

fn cmd_restore_backup(game_dir: &std::path::Path, archive: &std::path::Path, target: Option<&str>) {
    let manager = InstanceManager::new(game_dir);
    crate::log::header("Restore Backup");
    let (id, restored) = manager
        .restore(archive, target)
        .unwrap_or_else(|e| crate::die!(format!("Restore failed: {e}")));
    crate::success!("Restored {} file(s) into '{}'.", restored, id);
}

// ─── helpers ───────────────────────────────────────────────────────

fn resolve_mc_version(mc_version: Option<String>, game_dir: &std::path::Path) -> String {
    resolve_mc_version_quiet(mc_version, game_dir, false)
}

/// Same lookup, optionally suppressing the auto-detect message so JSON output
/// stays machine-readable.
fn resolve_mc_version_quiet(
    mc_version: Option<String>,
    game_dir: &std::path::Path,
    quiet: bool,
) -> String {
    if let Some(v) = mc_version {
        return v;
    }
    let installed = ModManager::list_installed_versions(game_dir);
    if installed.is_empty() {
        crate::die!(
            "No versions installed. Specify --version.\n  Download first: hot-rs-launcher download -v <version>"
        );
    }
    let v = installed.last().unwrap().clone();
    if !quiet {
        crate::info!("Auto-detected version: {}", v);
    }
    v
}

fn resolve_mc_version_or_latest(mc_version: Option<String>, game_dir: &std::path::Path) -> String {
    VersionManager::new(game_dir)
        .get_version_info(mc_version.as_deref())
        .unwrap_or_else(|e| crate::die!(format!("Cannot resolve Minecraft version: {e}")))
        .0
}

fn format_num(n: u64) -> String {
    let s = n.to_string();
    let mut result = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            result.push(',');
        }
        result.push(c);
    }
    result.chars().rev().collect()
}

#[cfg(test)]
mod cli_tests {
    use super::*;
    #[test]
    fn command_definition_is_consistent() {
        build_cli().debug_assert();
    }
    #[test]
    fn rejects_conflicts_and_out_of_range_arguments() {
        for args in [
            vec!["--forge", "--fabric"],
            vec!["--loader", "forge", "--neoforge"],
            vec!["--official", "--bmcl"],
            vec!["--threads", "0"],
            vec!["--threads", "65"],
            vec!["--width", "0"],
            vec!["--limit", "101"],
            vec!["-v", "../escape"],
            vec!["--loader", "bogus"],
            vec!["--ram", "0"],
            vec!["--max-speed", "invalid"],
            vec!["--mode", "invalid"],
            vec!["--theme", "invalid"],
            vec!["tui", "--lang", "invalid"],
        ] {
            assert!(build_cli()
                .try_get_matches_from(std::iter::once("hot-rs-launcher").chain(args))
                .is_err());
        }
    }
    #[test]
    fn ram_units_and_overflows() {
        assert_eq!(parse_ram("4G").unwrap(), 4096);
        assert_eq!(parse_ram("1.5 gb").unwrap(), 1536);
        assert_eq!(parse_ram("2048").unwrap(), 2048);
        for value in ["", "-1G", "0", "0.1M", "999999999999G", "NaN", "4T"] {
            assert!(parse_ram(value).is_err());
        }
    }
    #[test]
    fn launcher_and_minecraft_version_flags_are_distinct() {
        let parsed = build_cli()
            .try_get_matches_from(["hot-rs-launcher", "download", "-v", "1.21.4"])
            .unwrap();
        assert_eq!(parsed.get_one::<String>("version").unwrap(), "1.21.4");
        assert_eq!(
            build_cli()
                .try_get_matches_from(["hot-rs-launcher", "--launcher-version"])
                .unwrap_err()
                .kind(),
            clap::error::ErrorKind::DisplayVersion
        );
    }

    #[test]
    fn new_actions_and_launch_flags_parse() {
        for args in [
            vec!["list-java"],
            vec!["install-java", "--java-major", "21"],
            vec!["remove-version", "-v", "1.21.4", "--keep-saves"],
            vec!["rename-version", "-v", "1.21.4", "--name", "my-pack"],
            vec!["copy-version", "-v", "1.21.4", "--name", "copy-pack"],
            vec!["export-modpack", "-v", "1.21.4", "-o", "pack.mrpack"],
            vec![
                "import-modpack",
                "pack.mrpack",
                "--name",
                "pack",
                "--install-loader",
            ],
            vec!["update-mods", "-v", "1.21.4", "--apply", "--all"],
            vec!["diagnose", "-v", "1.21.4"],
            vec!["backup", "-v", "1.21.4", "--with-mods"],
            vec!["list-backups"],
            vec!["restore-backup", "b.zip", "-v", "1.21.4"],
            vec!["install-quilt", "-v", "1.21.4"],
            vec!["play", "--quilt", "--max-speed", "5M", "--no-chunked"],
            vec![
                "config", "-v", "1.21.4", "--ram", "6G", "--gc", "zgc", "--notes", "main",
            ],
            vec!["speedtest", "--json"],
            vec!["ping", "mc.example.com:25565", "--json"],
            vec!["wizard"],
            vec!["tui", "--mode", "expert", "--theme", "catppuccin"],
            vec![
                "play",
                "--gc",
                "g1",
                "--dry-run",
                "--server",
                "mc.example.com:25565",
                "--jvm-args",
                "-Dfoo=bar",
                "--fullscreen",
                "--no-diagnose",
            ],
        ] {
            assert!(
                build_cli()
                    .try_get_matches_from(std::iter::once("hot-rs-launcher").chain(args.clone()))
                    .is_ok(),
                "should accept {args:?}"
            );
        }
        for args in [
            vec!["play", "--gc", "bogus"],
            vec!["play", "--server", "a b"],
            vec!["install-java", "--java-major", "4"],
            vec!["play", "--server", "host:0"],
        ] {
            assert!(
                build_cli()
                    .try_get_matches_from(std::iter::once("hot-rs-launcher").chain(args.clone()))
                    .is_err(),
                "should reject {args:?}"
            );
        }
    }

    #[test]
    fn jvm_arguments_are_split_like_a_shell() {
        assert_eq!(
            split_args("-Dfoo='a b' -Xmx4G").unwrap(),
            vec!["-Dfoo=a b", "-Xmx4G"]
        );
        assert_eq!(split_args("a 'b c' d").unwrap(), vec!["a", "b c", "d"]);
        assert_eq!(split_args("").unwrap(), Vec::<String>::new());
        assert!(split_args("'unterminated").is_err());
        assert_eq!(split_args("  ").unwrap(), Vec::<String>::new());
    }
}
