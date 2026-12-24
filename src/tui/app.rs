//! TUI application state, input handling and backend event routing.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::style::Color;
use ratatui::widgets::ListState;

use crate::account::AccountManager;
use crate::auth::{
    client::{self, Client, Source},
    MicrosoftAuth,
};
use crate::content::{ShaderEntry, ShaderSupport};
use crate::discover::DiscoverKind;
use crate::http::{self, SourceMode};
use crate::instance::InstanceManager;
use crate::launcher::MinecraftLauncher;
use crate::mod_manager::ModManager;
use crate::progress::{self, BatchEvent, TransferEvent};
use crate::tui::config::{Settings, UxMode};
use crate::tui::i18n::{self, Lang};
use crate::tui::input::TextInput;
use crate::tui::jobs::{self, BackendEvent, EventSender, LogLevel};
use crate::tui::theme::{self, ThemeId};

pub const SPLASH_MS: u64 = 1100;
/// Number of rows rendered by the Settings screen.
pub const SETTINGS_ROWS: usize = 16;
/// Number of tools shown on the Tools & Maintenance screen.
pub const TOOLS_COUNT: usize = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Dashboard,
    Versions,
    Mods,
    Content,
    Accounts,
    Settings,
    Logs,
    About,
    Tools,
}

impl Screen {
    pub const ALL: [Screen; 9] = [
        Screen::Dashboard,
        Screen::Versions,
        Screen::Mods,
        Screen::Content,
        Screen::Accounts,
        Screen::Settings,
        Screen::Logs,
        Screen::About,
        Screen::Tools,
    ];

    pub fn title(self, lang: Lang) -> &'static str {
        match self {
            Screen::Dashboard => lang.pick("Dashboard", "概览"),
            Screen::Versions => lang.pick("Versions", "版本"),
            Screen::Mods => lang.pick("Mods", "模组"),
            Screen::Content => lang.pick("Content", "内容"),
            Screen::Accounts => lang.pick("Accounts", "账号"),
            Screen::Settings => lang.pick("Settings", "设置"),
            Screen::Logs => lang.pick("Activity", "活动"),
            Screen::About => lang.pick("About", "关于"),
            Screen::Tools => lang.pick("Tools", "工具"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Screen::Dashboard => "◈",
            Screen::Versions => "▤",
            Screen::Mods => "❖",
            Screen::Content => "▣",
            Screen::Accounts => "◉",
            Screen::Settings => "✧",
            Screen::Logs => "≡",
            Screen::About => "✦",
            Screen::Tools => "⌘",
        }
    }

    pub fn shortcut(self) -> char {
        match self {
            Screen::Dashboard => '1',
            Screen::Versions => '2',
            Screen::Mods => '3',
            Screen::Content => '4',
            Screen::Accounts => '5',
            Screen::Settings => '6',
            Screen::Logs => '7',
            Screen::About => '8',
            Screen::Tools => '9',
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0)
    }

    fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    fn previous(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

/// Which local content list the Content screen is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentKind {
    Saves,
    ResourcePacks,
    Shaders,
}

impl ContentKind {
    pub const ALL: [ContentKind; 3] = [Self::Saves, Self::ResourcePacks, Self::Shaders];

    pub fn title(self, lang: Lang) -> &'static str {
        match self {
            Self::Saves => lang.pick("Saves", "存档"),
            Self::ResourcePacks => lang.pick("Resource packs", "资源包"),
            Self::Shaders => lang.pick("Shaders", "光影包"),
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|kind| *kind == self).unwrap_or(0)
    }

    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn previous(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub at: Duration,
    pub level: LogLevel,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct VersionRow {
    pub id: String,
    pub kind: String,
    pub jar_size: u64,
    pub total_size: u64,
    /// Minecraft version this instance is based on (differs for modpacks).
    pub base: String,
    pub java_major: Option<u32>,
    pub loaders: Vec<String>,
    pub mods_enabled: usize,
    pub mods_disabled: usize,
    pub age: Option<Duration>,
    pub play_time_secs: u64,
    pub launch_count: u64,
    pub has_overrides: bool,
    pub override_summary: Option<String>,
    pub server: Option<String>,
    pub notes: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ModRow {
    /// Name shown in the list (without the `.disabled` suffix).
    pub display: String,
    /// Exact on-disk filename, including `.disabled` when applicable.
    pub file: String,
    pub enabled: bool,
    pub size: u64,
    /// Newest Modrinth version, when an update was detected.
    pub update: Option<String>,
    /// Parsed JAR metadata (fabric.mod.json / mods.toml / quilt.mod.json).
    pub meta: Option<crate::mod_manager::ModMeta>,
}

#[derive(Clone, Debug)]
pub struct AccountRow {
    pub provider: Option<String>,
    pub key: String,
    pub kind: String,
    pub username: String,
    pub uuid: String,
    pub expires_at: Option<f64>,
    pub default: bool,
}

impl AccountRow {
    pub fn needs_microsoft_refresh(&self) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        self.kind == "msa" && self.expires_at.unwrap_or_default() <= now + 60.0
    }
}

#[derive(Clone, Debug)]
pub struct RemoteVersion {
    pub id: String,
    pub kind: String,
    pub released: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PickerItem {
    pub id: String,
    pub label: String,
    pub meta: String,
    pub tag: String,
    pub installed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerKind {
    RemoteVersions,
    Loaders,
    InstalledVersions,
    JavaRuntimes,
    InstanceConfig,
    GameOptions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputAction {
    MicrosoftClient,
    OfflineName,
    JavaPath,
    JvmArgs,
    RenameVersion,
    CopyVersion,
    ExportModpack,
    ImportModpack,
    ImportAsset,
    ImportSave,
    ImportResourcePack,
    ImportShader,
    InstanceRam,
    InstanceJava,
    InstanceJvm,
    InstanceGc,
    InstanceWidth,
    InstanceHeight,
    InstanceServer,
    InstanceNotes,
    PingServer,
    AddServerBookmark,
    GameOptionValue,
}

#[derive(Clone, Debug)]
pub enum ConfirmAction {
    ChangeClient(Option<String>),
    Quit,
    UninstallMod(String),
    Logout,
    ClearLogs,
    DownloadVersion(String),
    InstallLoader(String),
    InstallMod {
        slug: String,
        title: String,
        version_id: Option<String>,
        loader_override: Option<String>,
    },
    ResetSettings,
    ResetInstance(String),
    RemoveVersion(String),
    BackupInstance(String),
    ApplyUpdates,
    DeleteSave(String),
    DeleteResourcePack(String),
    DeleteShader(String),
    InstallResourcePack {
        slug: String,
        title: String,
        version_id: Option<String>,
    },
    InstallShader {
        slug: String,
        title: String,
        version_id: Option<String>,
        support: ShaderSupport,
    },
    InstallDataPack {
        slug: String,
        title: String,
        version_id: Option<String>,
    },
    InstallModpack {
        slug: String,
        title: String,
        version_id: Option<String>,
    },
    InstallOptimizations,
    Repair {
        deep: bool,
    },
    ApplyPrune,
    InstallJava(u32),
    SetAllMods(bool),
    Dismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickAction {
    CurseForge,
    Download,
    Loader,
    SearchMods,
    Accounts,
    Speedtest,
    Doctor,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginMode {
    Browser,
    ManualBrowser,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuspendTask {
    CurseForge,
    External(bool),
    Launch,
    Login(LoginMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppCommand {
    None,
    Suspend(SuspendTask),
}

/// Clickable regions are registered by the renderer and consumed by the event
/// loop after the next frame. Coordinates are absolute terminal cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Noop,
    Nav(Screen),
    PickInstance,
    InstanceConfigShortcut,
    GameOptionsShortcut,
    OpenPalette,
    PaletteRow(usize),
    DashboardPrimary,
    ActivateInstance(usize),
    DashboardActivity,
    QuickAction(QuickAction),
    StatVersions,
    StatMods,
    StatSettings,
    SettingsRow(usize),
    SettingsDecrease(usize),
    SettingsIncrease(usize),
    VersionsRow(usize),
    ModsRow(usize),
    ContentTab(usize),
    ContentRow(usize),
    AccountsRow(usize),
    ToolsRow(usize),
    ToolsRun,
    ToolsApplyMirror,
    ToolsApplyPrune,
    ToolsPingInput,
    ToolsAddServer,
    ToolsSetServer,
    ToolsToggleLogErrors,
    ToolsServerRow(usize),
    SearchInput,
    SearchRow(usize),
    SearchKindTab(usize),
    DetailBack,
    DetailVersionRow(usize),
    DetailFilterMc,
    DetailFilterLoader,
    DetailFilterChannel,
    DetailFilterSort,
    DetailFilterCompat,
    DetailInstallSelected,
    DetailInstallRecommended,
    DetailInspectDep(usize),
    PickerRow(usize),
    LoginRow(usize),
    AccountKey(char),
    ClientKey(KeyCode),
    ConfirmYes,
    ConfirmNo,
    CloseModal,
    DropImportRow(usize),
    DropImportToggleLoader,
    DropImportToggleEnable,
    DropImportConfirm,
    JobCancel,
}

pub struct PickerState {
    pub title: String,
    pub hint: String,
    pub kind: PickerKind,
    pub input: TextInput,
    pub items: Vec<PickerItem>,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub list_state: ListState,
    pub loading: bool,
    pub error: Option<String>,
}

impl PickerState {
    pub fn new(
        title: impl Into<String>,
        hint: impl Into<String>,
        kind: PickerKind,
        items: Vec<PickerItem>,
    ) -> Self {
        let mut picker = Self {
            title: title.into(),
            hint: hint.into(),
            kind,
            input: TextInput::new(""),
            items,
            filtered: Vec::new(),
            selected: 0,
            list_state: ListState::default(),
            loading: false,
            error: None,
        };
        picker.refilter();
        picker
    }

    pub fn set_items(&mut self, items: Vec<PickerItem>) {
        self.items = items;
        self.refilter();
    }

    pub fn refilter(&mut self) {
        let query = self.input.value().to_ascii_lowercase();
        self.filtered = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                query.is_empty()
                    || item.id.to_ascii_lowercase().contains(&query)
                    || item.label.to_ascii_lowercase().contains(&query)
                    || item.meta.to_ascii_lowercase().contains(&query)
                    || item.tag.to_ascii_lowercase().contains(&query)
                    || (item.installed && "installed".contains(&query))
            })
            .map(|(index, _)| index)
            .collect();
        self.selected = 0;
        self.list_state = ListState::default();
        if !self.filtered.is_empty() {
            self.list_state.select(Some(0));
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.filtered.is_empty() {
            return;
        }
        let max = self.filtered.len() - 1;
        let next = (self.selected as isize + delta).clamp(0, max as isize) as usize;
        self.selected = next;
        self.list_state.select(Some(next));
    }

    pub fn page(&mut self, delta: isize) {
        self.move_selection(delta * 8);
    }

    pub fn selected_item(&self) -> Option<&PickerItem> {
        self.filtered
            .get(self.selected)
            .and_then(|index| self.items.get(*index))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CommandItem {
    pub id: &'static str,
    pub category: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
    pub shortcut: &'static str,
    pub keywords: &'static str,
}

pub fn palette_commands(lang: Lang) -> Vec<CommandItem> {
    let tr = |en: &'static str, zh: &'static str| lang.pick(en, zh);
    vec![
        CommandItem {
            id: "play",
            category: tr("ACTION", "操作"),
            title: tr(
                "Launch active Minecraft instance",
                "启动当前活跃 Minecraft 实例",
            ),
            hint: tr(
                "Start the active version with current settings",
                "按当前配置启动活跃版本",
            ),
            shortcut: "Enter",
            keywords: "play launch start run game",
        },
        CommandItem {
            id: "download-version",
            category: tr("ACTION", "操作"),
            title: tr("Download Minecraft version", "下载 Minecraft 版本"),
            hint: tr(
                "Browse Mojang manifest and install a version",
                "浏览 Mojang 版本清单并下载",
            ),
            shortcut: "n",
            keywords: "download install version manifest release snapshot",
        },
        CommandItem {
            id: "install-loader",
            category: tr("ACTION", "操作"),
            title: tr("Select or install Mod Loader", "选择或安装模组加载器"),
            hint: tr(
                "Fabric, Quilt, NeoForge, or Forge",
                "Fabric、Quilt、NeoForge 或 Forge",
            ),
            shortcut: "i",
            keywords: "loader fabric quilt forge neoforge modloader",
        },
        CommandItem {
            id: "search-curseforge",
            category: tr("DISCOVER", "发现"),
            title: tr("Search CurseForge", "搜索 CurseForge"),
            hint: tr(
                "Search, review and install an exact file",
                "搜索、查看详情并安装确切文件",
            ),
            shortcut: "C",
            keywords: "curseforge cf modpack resourcepack shaders",
        },
        CommandItem {
            id: "external-auth",
            category: tr("ACCOUNT", "账号"),
            title: tr("Bind external account", "绑定外置账号"),
            hint: tr(
                "Yggdrasil for this instance only",
                "仅用于当前实例的 Yggdrasil 认证",
            ),
            shortcut: "5 y",
            keywords: "ely.by yggdrasil authlib-injector external login",
        },
        CommandItem {
            id: "search-mods",
            category: tr("DISCOVER", "发现"),
            title: tr("Browse / Search Modrinth Mods", "浏览 / 搜索 Modrinth 模组"),
            hint: tr(
                "Discover and install mods for the active instance",
                "为活跃实例浏览并安装模组",
            ),
            shortcut: "s",
            keywords: "modrinth search browse mods sodium iris",
        },
        CommandItem {
            id: "search-packs",
            category: tr("DISCOVER", "发现"),
            title: tr("Browse Modrinth Resource Packs", "浏览 Modrinth 资源包"),
            hint: tr(
                "Download and enable texture & resource packs",
                "下载并启用材质/资源包",
            ),
            shortcut: "",
            keywords: "resourcepack texture pack modrinth",
        },
        CommandItem {
            id: "search-shaders",
            category: tr("DISCOVER", "发现"),
            title: tr("Browse Modrinth Shaders", "浏览 Modrinth 光影包"),
            hint: tr(
                "Download shaders with Iris / OptiFine hints",
                "下载光影包并检测 Iris / OptiFine 支持",
            ),
            shortcut: "",
            keywords: "shader shaders iris optifine modrinth",
        },
        CommandItem {
            id: "search-datapacks",
            category: tr("DISCOVER", "发现"),
            title: tr("Browse Modrinth Data Packs", "浏览 Modrinth 数据包"),
            hint: tr(
                "Inspect versions & download data packs for the active instance",
                "查看版本详情并下载数据包到活跃实例",
            ),
            shortcut: "",
            keywords: "datapack data pack modrinth worldgen",
        },
        CommandItem {
            id: "search-modpacks",
            category: tr("DISCOVER", "发现"),
            title: tr("Browse Modrinth Modpacks", "浏览 Modrinth 整合包"),
            hint: tr(
                "Inspect versions & import .mrpack modpacks as isolated instances",
                "浏览整合包版本并一键下载导入为独立实例",
            ),
            shortcut: "",
            keywords: "modpack mrpack pack modrinth fabulously",
        },
        CommandItem {
            id: "check-updates",
            category: tr("MODS", "模组"),
            title: tr("Check Modrinth mod updates", "检查 Modrinth 模组更新"),
            hint: tr(
                "Hash installed jars and compare with Modrinth",
                "校验已安装模组哈希并检查更新",
            ),
            shortcut: "u",
            keywords: "update upgrade mods check",
        },
        CommandItem {
            id: "import-modpack",
            category: tr("INSTANCE", "实例"),
            title: tr(
                "Import modpack (.mrpack / .zip)",
                "导入整合包（.mrpack / 传统 .zip）",
            ),
            hint: tr(
                "Modrinth, CurseForge, MCBBS, MultiMC/Prism, HMCL or bundled .zip",
                "支持 Modrinth / CurseForge / MCBBS / MultiMC / HMCL 与传统客户端 .zip",
            ),
            shortcut: "I",
            keywords: "import modpack mrpack zip curseforge mcbbs multimc prism hmcl pack",
        },
        CommandItem {
            id: "import-asset",
            category: tr("CONTENT", "内容"),
            title: tr(
                "Import local asset (or drag & drop)",
                "导入本地资产（或直接拖放到终端）",
            ),
            hint: tr(
                "Auto-detect modpack, .jar mod, world save, resource/shader/data pack",
                "自动识别整合包、模组 JAR、世界存档、资源包、光影包、数据包与备份",
            ),
            shortcut: "",
            keywords: "import drop drag file jar zip pack shader save world datapack",
        },
        CommandItem {
            id: "backup-instance",
            category: tr("INSTANCE", "实例"),
            title: tr("Backup active instance", "备份当前实例"),
            hint: tr(
                "Archive saves, config and options as a zip",
                "将存档、配置和选项打包备份",
            ),
            shortcut: "B",
            keywords: "backup archive instance zip",
        },
        CommandItem {
            id: "tool-doctor",
            category: tr("TOOLS", "工具"),
            title: tr("Run Environment Doctor", "运行环境诊断 (Doctor)"),
            hint: tr(
                "Check Java, memory, directory, accounts and network",
                "检查 Java、内存、目录、账号与网络",
            ),
            shortcut: "9",
            keywords: "doctor diagnostics health check system",
        },
        CommandItem {
            id: "tool-speedtest",
            category: tr("TOOLS", "工具"),
            title: tr("Benchmark Download Mirrors", "下载镜像测速 (Speedtest)"),
            hint: tr(
                "Test Mojang Official vs BMCLAPI latency and speed",
                "测试 Mojang 官方与 BMCLAPI 延迟和带宽",
            ),
            shortcut: "",
            keywords: "speedtest mirror bmcl official latency benchmark",
        },
        CommandItem {
            id: "tool-repair",
            category: tr("TOOLS", "工具"),
            title: tr("Quick Repair missing files", "快速修复缺失文件"),
            hint: tr(
                "Re-download any missing jars, libraries or assets",
                "补全缺失的客户端、库与资源文件",
            ),
            shortcut: "",
            keywords: "repair fix missing files verify",
        },
        CommandItem {
            id: "tool-repair-deep",
            category: tr("TOOLS", "工具"),
            title: tr("Deep Repair (re-verify SHA-1)", "深度校验与修复 (SHA-1)"),
            hint: tr(
                "Re-hash every cached file and repair corruption",
                "全量重算 SHA-1 并修复损坏文件",
            ),
            shortcut: "",
            keywords: "deep repair sha1 verify checksum corrupt",
        },
        CommandItem {
            id: "tool-prune",
            category: tr("TOOLS", "工具"),
            title: tr("Scan Unused Cache (Prune)", "扫描可清理缓存 (Prune)"),
            hint: tr(
                "Find libraries and assets no longer referenced",
                "查找不再被引用的库与资源对象",
            ),
            shortcut: "",
            keywords: "prune clean cache disk space free",
        },
        CommandItem {
            id: "tool-diagnose",
            category: tr("TOOLS", "工具"),
            title: tr("Analyze Latest Crash Report", "分析最近一次崩溃报告"),
            hint: tr(
                "Inspect crash-reports and logs/latest.log",
                "检查崩溃报告和 latest.log 原因",
            ),
            shortcut: "",
            keywords: "crash diagnose analyze log error",
        },
        CommandItem {
            id: "tool-servers",
            category: tr("TOOLS", "工具"),
            title: tr("Server Ping & Bookmarks", "服务器测速与书签"),
            hint: tr(
                "Concurrently ping saved servers via SLP",
                "并发检测已保存服务器延迟、人数与版本",
            ),
            shortcut: "S",
            keywords: "server ping slp motd latency multiplayer bookmark",
        },
        CommandItem {
            id: "tool-game-logs",
            category: tr("TOOLS", "工具"),
            title: tr("View Instance Game Logs", "查看实例游戏日志"),
            hint: tr(
                "Inspect latest.log and crash reports directly in TUI",
                "在终端中直接查看 latest.log 与崩溃报告",
            ),
            shortcut: "L",
            keywords: "log logs latest crash tail error warn debug",
        },
        CommandItem {
            id: "tool-disk-stats",
            category: tr("TOOLS", "工具"),
            title: tr("Disk Usage & Playtime Stats", "磁盘占用与游玩统计"),
            hint: tr(
                "Breakdown of storage across caches and instances",
                "按缓存与实例统计存储空间与游玩时长",
            ),
            shortcut: "u",
            keywords: "disk usage storage stats size playtime space",
        },
        CommandItem {
            id: "select",
            category: tr("INSTANCE", "实例"),
            title: tr("Select instance", "选择当前实例"),
            hint: tr(
                "Switch the CLI and TUI target",
                "切换 CLI 和 TUI 的当前版本",
            ),
            shortcut: "F6",
            keywords: "select switch version instance 切换版本",
        },
        CommandItem {
            id: "instance-config",
            category: tr("INSTANCE", "实例"),
            title: tr("Instance launch settings", "实例启动设置"),
            hint: tr(
                "RAM, Java, JVM, GC, window and server",
                "内存、Java、JVM、GC、窗口和服务器",
            ),
            shortcut: "F7",
            keywords: "config java ram gc server settings",
        },
        CommandItem {
            id: "game-options",
            category: tr("INSTANCE", "实例"),
            title: tr("Edit Minecraft options.txt", "编辑 Minecraft options.txt"),
            hint: tr(
                "Apply FPS presets or edit render distance, FOV and language",
                "一键应用帧率预设或修改视距、帧率上限与语言",
            ),
            shortcut: "F8",
            keywords: "options txt preset performance balanced quality fps render distance fov",
        },
        CommandItem {
            id: "mods-enable-all",
            category: tr("MODS", "模组"),
            title: tr("Enable All Mods", "启用当前实例全部模组"),
            hint: tr(
                "Re-enable every disabled .jar.disabled mod",
                "批量启用全部已禁用的模组",
            ),
            shortcut: "E",
            keywords: "mods enable all batch toggle",
        },
        CommandItem {
            id: "mods-disable-all",
            category: tr("MODS", "模组"),
            title: tr("Disable All Mods", "禁用当前实例全部模组"),
            hint: tr(
                "Temporarily disable every mod for troubleshooting",
                "批量禁用全部模组以便排查冲突",
            ),
            shortcut: "D",
            keywords: "mods disable all batch toggle bisect",
        },
        CommandItem {
            id: "export-logs",
            category: tr("TOOLS", "工具"),
            title: tr("Export Activity Log", "导出活动日志"),
            hint: tr(
                "Save current session logs to launcher_activity.log",
                "将当前会话活动日志保存到 launcher_activity.log",
            ),
            shortcut: "w",
            keywords: "export save activity log file",
        },
        CommandItem {
            id: "install-java-21",
            category: tr("TOOLS", "工具"),
            title: tr(
                "Install Java 21 (Mojang runtime)",
                "安装 Java 21 (Mojang 运行时)",
            ),
            hint: tr(
                "Required for Minecraft 1.20.5+",
                "适用于 Minecraft 1.20.5 及以上",
            ),
            shortcut: "",
            keywords: "java 21 jdk jre runtime install",
        },
        CommandItem {
            id: "install-java-17",
            category: tr("TOOLS", "工具"),
            title: tr(
                "Install Java 17 (Mojang runtime)",
                "安装 Java 17 (Mojang 运行时)",
            ),
            hint: tr(
                "Required for Minecraft 1.18 – 1.20.4",
                "适用于 Minecraft 1.18 – 1.20.4",
            ),
            shortcut: "",
            keywords: "java 17 jdk jre runtime install",
        },
        CommandItem {
            id: "auto-ram",
            category: tr("PREF", "偏好"),
            title: tr(
                "Auto-recommend RAM for this host",
                "根据本机内存智能推荐 -Xmx",
            ),
            hint: tr(
                "Detect physical memory and pick a safe heap size",
                "检测物理内存并自动设定合理堆内存",
            ),
            shortcut: "a",
            keywords: "ram memory auto recommend xmx heap",
        },
        CommandItem {
            id: "mode-cycle",
            category: tr("PREF", "偏好"),
            title: tr(
                "Cycle UX Mode (Guided / Standard / Expert)",
                "切换体验模式（引导 / 标准 / 专家）",
            ),
            hint: tr(
                "Adapt dashboard density and guidance level",
                "切换引导清单、标准布局或专家高密度面板",
            ),
            shortcut: "",
            keywords: "mode ux guided standard expert novice beginner pro",
        },
        CommandItem {
            id: "theme-cycle",
            category: tr("PREF", "偏好"),
            title: tr("Cycle Color Theme", "切换配色主题"),
            hint: tr(
                "Emerald · Catppuccin · Tokyo Night · Nord · Classic",
                "翡翠深灰 · Catppuccin · Tokyo Night · 北欧冰蓝 · 经典",
            ),
            shortcut: "",
            keywords: "theme color palette emerald catppuccin tokyo nord classic",
        },
        CommandItem {
            id: "lang-toggle",
            category: tr("PREF", "偏好"),
            title: tr(
                "Switch Language (English / 中文)",
                "切换界面语言（English / 中文）",
            ),
            hint: tr(
                "Apply immediately across every screen",
                "立即在所有界面生效",
            ),
            shortcut: "",
            keywords: "language chinese english en zh i18n",
        },
        CommandItem {
            id: "nav-dashboard",
            category: tr("GO TO", "跳转"),
            title: tr("Go to Dashboard", "跳转到 概览 (Dashboard)"),
            hint: "",
            shortcut: "1",
            keywords: "dashboard home overview",
        },
        CommandItem {
            id: "nav-versions",
            category: tr("GO TO", "跳转"),
            title: tr("Go to Versions & Instances", "跳转到 版本与实例 (Versions)"),
            hint: "",
            shortcut: "2",
            keywords: "versions instances",
        },
        CommandItem {
            id: "nav-mods",
            category: tr("GO TO", "跳转"),
            title: tr("Go to Mods", "跳转到 模组管理 (Mods)"),
            hint: "",
            shortcut: "3",
            keywords: "mods jar",
        },
        CommandItem {
            id: "nav-content",
            category: tr("GO TO", "跳转"),
            title: tr(
                "Go to Content (Saves / Packs / Shaders)",
                "跳转到 内容管理（存档/资源包/光影）",
            ),
            hint: "",
            shortcut: "4",
            keywords: "content saves worlds resourcepacks shaders",
        },
        CommandItem {
            id: "nav-accounts",
            category: tr("GO TO", "跳转"),
            title: tr("Go to Accounts", "跳转到 账号管理 (Accounts)"),
            hint: "",
            shortcut: "5",
            keywords: "accounts login msa microsoft offline",
        },
        CommandItem {
            id: "nav-settings",
            category: tr("GO TO", "跳转"),
            title: tr("Go to Settings", "跳转到 偏好设置 (Settings)"),
            hint: "",
            shortcut: "6",
            keywords: "settings preferences config",
        },
        CommandItem {
            id: "nav-logs",
            category: tr("GO TO", "跳转"),
            title: tr("Go to Activity Log", "跳转到 活动日志 (Activity)"),
            hint: "",
            shortcut: "7",
            keywords: "logs activity history",
        },
        CommandItem {
            id: "nav-tools",
            category: tr("GO TO", "跳转"),
            title: tr("Go to Tools & Maintenance", "跳转到 工具与维护 (Tools)"),
            hint: "",
            shortcut: "9",
            keywords: "tools maintenance doctor speedtest repair prune",
        },
        CommandItem {
            id: "nav-about",
            category: tr("GO TO", "跳转"),
            title: tr("Go to About", "跳转到 关于 (About)"),
            hint: "",
            shortcut: "8",
            keywords: "about repo license author",
        },
        CommandItem {
            id: "help",
            category: tr("HELP", "帮助"),
            title: tr("Open Keyboard Shortcuts & Help", "打开快捷键与帮助"),
            hint: "",
            shortcut: "?",
            keywords: "help shortcuts keys manual",
        },
    ]
}

pub struct CommandPaletteState {
    pub input: TextInput,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub list_state: ListState,
}

impl CommandPaletteState {
    pub fn new(lang: Lang) -> Self {
        let mut state = Self {
            input: TextInput::new("").with_max_chars(128),
            filtered: Vec::new(),
            selected: 0,
            list_state: ListState::default(),
        };
        state.refilter(lang);
        state
    }

    pub fn refilter(&mut self, lang: Lang) {
        let commands = palette_commands(lang);
        let query = self.input.value().trim().to_ascii_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        self.filtered = commands
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                if terms.is_empty() {
                    return true;
                }
                let hay = format!(
                    "{} {} {} {} {}",
                    item.title.to_ascii_lowercase(),
                    item.category.to_ascii_lowercase(),
                    item.hint.to_ascii_lowercase(),
                    item.keywords.to_ascii_lowercase(),
                    item.id.to_ascii_lowercase()
                );
                terms.iter().all(|term| hay.contains(term))
            })
            .map(|(index, _)| index)
            .collect();
        self.selected = 0;
        self.list_state = ListState::default();
        if !self.filtered.is_empty() {
            self.list_state.select(Some(0));
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.filtered.is_empty() {
            return;
        }
        let max = self.filtered.len() - 1;
        let next = (self.selected as isize + delta).clamp(0, max as isize) as usize;
        self.selected = next;
        self.list_state.select(Some(next));
    }

    pub fn selected_command(&self, lang: Lang) -> Option<CommandItem> {
        let commands = palette_commands(lang);
        self.filtered
            .get(self.selected)
            .and_then(|index| commands.get(*index).copied())
    }
}

pub struct DropImportState {
    pub assets: Vec<crate::asset_import::DetectedAsset>,
    pub selected: usize,
    pub target_instance: Option<String>,
    pub install_loader: bool,
    pub enable_packs: bool,
}

impl DropImportState {
    pub fn has_modpack(&self) -> bool {
        self.assets.iter().any(|a| a.kind.is_modpack())
    }

    pub fn has_enableable_pack(&self) -> bool {
        self.assets.iter().any(|a| a.kind.supports_enable())
    }

    pub fn needs_instance(&self) -> bool {
        self.assets.iter().any(|a| a.kind.needs_instance())
    }

    pub fn supported_count(&self) -> usize {
        self.assets.iter().filter(|a| a.kind.is_supported()).count()
    }
}

pub enum Modal {
    ClientSetup {
        client: Client,
        scroll: usize,
    },
    Help {
        scroll: usize,
    },
    Confirm {
        title: String,
        lines: Vec<String>,
        action: ConfirmAction,
        danger: bool,
    },
    Input {
        title: String,
        hint: String,
        input: TextInput,
        action: InputAction,
        error: Option<String>,
    },
    Picker(PickerState),
    Login {
        selected: usize,
    },
    CommandPalette(CommandPaletteState),
    DropImport(DropImportState),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchFocus {
    #[default]
    Input,
    Results,
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub title: String,
    pub slug: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
    pub categories: String,
    pub loaders: Vec<String>,
    pub installed: bool,
    pub installed_version: Option<String>,
}

/// State for the HMCL/PCL2-style resource detail & version picker view
/// nested inside the Discover overlay.
#[derive(Default)]
pub struct ProjectDetailState {
    pub open: bool,
    pub slug: String,
    pub title: String,
    pub loading: bool,
    pub error: Option<String>,
    pub request: u64,
    pub detail: Option<crate::discover::ProjectDetail>,
    pub mc_filter: Option<String>,
    pub loader_filter: Option<String>,
    pub channel: crate::discover::ChannelFilter,
    pub sort: crate::discover::DetailSort,
    pub compatible_only: bool,
    pub selected: usize,
    pub list_state: ListState,
    pub dep_cursor: usize,
    /// Breadcrumb stack of `(slug, title)` when drilling into a dependency.
    pub history: Vec<(String, String)>,
}

impl ProjectDetailState {
    pub fn filtered_indices(&self) -> Vec<usize> {
        let Some(detail) = self.detail.as_ref() else {
            return Vec::new();
        };
        detail.filtered_versions(
            self.mc_filter.as_deref(),
            self.loader_filter.as_deref(),
            self.channel,
            self.sort,
            self.compatible_only,
        )
    }

    pub fn selected_version(&self) -> Option<&crate::discover::VersionDetail> {
        let detail = self.detail.as_ref()?;
        let indices = self.filtered_indices();
        let &idx = indices.get(self.selected)?;
        detail.versions.get(idx)
    }

    pub fn sync_selection(&mut self) {
        let indices = self.filtered_indices();
        if indices.is_empty() {
            self.selected = 0;
            self.list_state = ListState::default();
            self.dep_cursor = 0;
            return;
        }
        // Prefer keeping the recommended build focused on first load / filter reset.
        if self.selected >= indices.len() {
            self.selected = 0;
        }
        self.list_state = ListState::default();
        self.list_state.select(Some(self.selected));
        self.dep_cursor = 0;
    }

    pub fn select_recommended_if_visible(&mut self) {
        let indices = self.filtered_indices();
        if let (Some(detail), false) = (self.detail.as_ref(), indices.is_empty()) {
            if let Some(rec_id) = detail.recommended_version_id.as_deref() {
                if let Some(pos) = indices
                    .iter()
                    .position(|&idx| detail.versions[idx].id == rec_id)
                {
                    self.selected = pos;
                    self.list_state.select(Some(pos));
                    self.dep_cursor = 0;
                    return;
                }
            }
        }
        self.selected = 0;
        self.sync_selection();
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.filtered_indices().len();
        if count == 0 {
            self.selected = 0;
            self.list_state.select(None);
            return;
        }
        let next = (self.selected as isize + delta).clamp(0, count as isize - 1) as usize;
        self.selected = next;
        self.list_state.select(Some(next));
        self.dep_cursor = 0;
    }

    pub fn cycle_mc_filter(&mut self) {
        let Some(detail) = self.detail.as_ref() else {
            return;
        };
        let mut options: Vec<Option<String>> = vec![None];
        if let Some(target) = detail.target_mc.as_ref() {
            options.push(Some(target.clone()));
        }
        for gv in detail.supported_mc_versions.iter().take(12) {
            if !options.iter().any(|o| o.as_deref() == Some(gv.as_str())) {
                options.push(Some(gv.clone()));
            }
        }
        let cur = options
            .iter()
            .position(|o| o.as_deref() == self.mc_filter.as_deref())
            .unwrap_or(0);
        self.mc_filter = options[(cur + 1) % options.len()].clone();
        // When user explicitly picks a specific MC version, disable target-only hiding.
        if self.mc_filter.is_some() && self.mc_filter.as_deref() != detail.target_mc.as_deref() {
            self.compatible_only = false;
        }
        self.selected = 0;
        self.sync_selection();
    }

    pub fn cycle_loader_filter(&mut self) {
        let Some(detail) = self.detail.as_ref() else {
            return;
        };
        let mut options: Vec<Option<String>> = vec![None];
        for loader in &detail.supported_loaders {
            if !options
                .iter()
                .any(|o| o.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(loader)))
            {
                options.push(Some(loader.clone()));
            }
        }
        let cur = options
            .iter()
            .position(|o| match (o.as_deref(), self.loader_filter.as_deref()) {
                (None, None) => true,
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => false,
            })
            .unwrap_or(0);
        self.loader_filter = options[(cur + 1) % options.len()].clone();
        if self.loader_filter.is_some()
            && self
                .loader_filter
                .as_deref()
                .zip(detail.target_loader.as_deref())
                .is_some_and(|(a, b)| !a.eq_ignore_ascii_case(b))
        {
            self.compatible_only = false;
        }
        self.selected = 0;
        self.sync_selection();
    }

    pub fn cycle_channel(&mut self) {
        self.channel = self.channel.next();
        self.selected = 0;
        self.sync_selection();
    }

    pub fn cycle_sort(&mut self) {
        self.sort = self.sort.next();
        self.selected = 0;
        self.sync_selection();
    }

    pub fn toggle_compatible_only(&mut self) {
        self.compatible_only = !self.compatible_only;
        if self.compatible_only {
            self.mc_filter = None;
            self.loader_filter = None;
        }
        self.selected = 0;
        self.sync_selection();
    }

    pub fn inspectable_deps(&self) -> Vec<&crate::discover::ProjectDependency> {
        let Some(ver) = self.selected_version() else {
            return Vec::new();
        };
        ver.dependencies
            .iter()
            .filter(|d| d.slug.is_some() || d.project_id.is_some())
            .collect()
    }
}

pub struct SearchState {
    pub open: bool,
    pub kind: DiscoverKind,
    pub input: TextInput,
    pub focus: SearchFocus,
    pub results: Vec<SearchHit>,
    pub selected: usize,
    pub list_state: ListState,
    pub loading: bool,
    pub error: Option<String>,
    pub request: u64,
    pub page: u32,
    pub sort: String,
    pub category: Option<String>,
    pub browse: bool,
    pub total_hits: u64,
    pub detail: ProjectDetailState,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            open: false,
            kind: DiscoverKind::Mods,
            input: TextInput::new(""),
            focus: SearchFocus::Input,
            results: Vec::new(),
            selected: 0,
            list_state: ListState::default(),
            loading: false,
            error: None,
            request: 0,
            page: 0,
            sort: "relevance".into(),
            category: None,
            browse: true,
            total_hits: 0,
            detail: ProjectDetailState::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub text: String,
    pub level: LogLevel,
    pub born: Instant,
    pub ttl: Duration,
}

#[derive(Clone, Debug)]
pub struct Particle {
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub life: f64,
    pub max_life: f64,
    pub glyph: char,
    pub color: Color,
}

#[derive(Clone, Debug)]
pub struct TransferInfo {
    pub label: String,
    pub bytes: u64,
    pub total: Option<u64>,
    pub done: bool,
    pub at: Instant,
}

pub struct JobView {
    pub retry_version: Option<String>,
    pub id: u64,
    pub title: String,
    pub phase_index: usize,
    pub phase_total: usize,
    pub phase_label: String,
    pub transfers: HashMap<String, TransferInfo>,
    pub done_ids: HashSet<String>,
    pub total_bytes: u64,
    pub done_files: usize,
    pub active_files: usize,
    pub latest: Option<TransferInfo>,
    pub batch_label: Option<String>,
    pub batch_done_files: usize,
    pub batch_total_files: usize,
    pub batch_done_bytes: u64,
    pub batch_total_bytes: u64,
    pub batch_active_workers: usize,
    pub batch_source: Option<String>,
    pub batch_chunked: bool,
    pub batch_retries: usize,
    last_batch_bytes: u64,
    pub started: Instant,
    pub last_rate_at: Instant,
    pub last_rate_bytes: u64,
    pub rate: f64,
    pub peak_rate: f64,
    pub rate_history: VecDeque<u64>,
    pub display_ratio: f64,
    pub log_tail: VecDeque<(LogLevel, String)>,
    pub finished: Option<Result<String, String>>,
    pub finished_at: Option<Instant>,
    pub cancel_requested: bool,
}

impl JobView {
    pub fn new(id: u64, title: impl Into<String>) -> Self {
        let now = Instant::now();
        Self {
            id,
            title: title.into(),
            phase_index: 1,
            phase_total: 1,
            phase_label: "Preparing".into(),
            transfers: HashMap::new(),
            done_ids: HashSet::new(),
            total_bytes: 0,
            done_files: 0,
            active_files: 0,
            latest: None,
            batch_label: None,
            batch_done_files: 0,
            batch_total_files: 0,
            batch_done_bytes: 0,
            batch_total_bytes: 0,
            batch_active_workers: 0,
            batch_source: None,
            batch_chunked: false,
            batch_retries: 0,
            last_batch_bytes: 0,
            started: now,
            last_rate_at: now,
            last_rate_bytes: 0,
            rate: 0.0,
            peak_rate: 0.0,
            rate_history: VecDeque::new(),
            display_ratio: 0.0,
            log_tail: VecDeque::new(),
            finished: None,
            finished_at: None,
            retry_version: None,
            cancel_requested: false,
        }
    }

    pub fn on_phase(&mut self, index: usize, total: usize, label: String) {
        self.phase_index = index.max(1);
        self.phase_total = total.max(1);
        self.phase_label = label;
        self.latest = None;
        self.batch_label = None;
        self.batch_done_files = 0;
        self.batch_total_files = 0;
        self.batch_done_bytes = 0;
        self.batch_total_bytes = 0;
        self.batch_active_workers = 0;
        self.last_batch_bytes = 0;
    }

    pub fn on_batch(&mut self, batch: BatchEvent) {
        let delta = if batch.done_bytes >= self.last_batch_bytes {
            batch.done_bytes - self.last_batch_bytes
        } else {
            batch.done_bytes
        };
        self.last_batch_bytes = batch.done_bytes;
        self.total_bytes = self.total_bytes.saturating_add(delta);
        self.batch_label = Some(batch.label);
        self.batch_done_files = batch.done_files;
        self.batch_total_files = batch.total_files;
        self.batch_done_bytes = batch.done_bytes;
        self.batch_total_bytes = batch.total_bytes;
        self.batch_active_workers = batch.active_workers;
        self.batch_source = Some(batch.source);
        self.batch_chunked = batch.chunked;
        self.batch_retries = batch.retries;
        self.done_files = self.done_files.max(batch.done_files);
        self.active_files = batch.active_workers;
    }

    pub fn on_transfer(&mut self, transfer: TransferEvent) {
        let now = Instant::now();
        let previous = self
            .transfers
            .get(&transfer.id)
            .map(|info| info.bytes)
            .unwrap_or(0);
        if transfer.bytes > previous {
            self.total_bytes += transfer.bytes - previous;
        }
        if transfer.done && self.done_ids.insert(transfer.id.clone()) {
            self.done_files += 1;
        }
        let info = TransferInfo {
            label: transfer.label.clone(),
            bytes: transfer.bytes,
            total: transfer.total,
            done: transfer.done,
            at: now,
        };
        self.latest = Some(info.clone());
        self.transfers.insert(transfer.id, info);
        self.active_files = self.transfers.values().filter(|info| !info.done).count();
        if self.transfers.len() > 1024 {
            self.transfers
                .retain(|_, info| !info.done || info.at.elapsed() < Duration::from_secs(2));
        }
    }

    fn sub_phase_ratio(&self) -> Option<f64> {
        if self.batch_total_bytes > 0 {
            return Some(
                (self.batch_done_bytes as f64 / self.batch_total_bytes as f64).clamp(0.0, 1.0),
            );
        }
        if self.batch_total_files > 0 {
            return Some(
                (self.batch_done_files as f64 / self.batch_total_files as f64).clamp(0.0, 1.0),
            );
        }
        let info = self.current_transfer()?;
        let total = info.total.filter(|total| *total > 0)?;
        Some((info.bytes as f64 / total as f64).clamp(0.0, 1.0))
    }

    pub fn remaining_bytes(&self) -> Option<u64> {
        if self.batch_total_bytes > self.batch_done_bytes {
            return Some(self.batch_total_bytes - self.batch_done_bytes);
        }
        let info = self.current_transfer()?;
        let total = info.total?;
        (total > info.bytes).then_some(total - info.bytes)
    }

    pub fn target_ratio(&self) -> Option<f64> {
        if let Some(result) = &self.finished {
            return match result {
                Ok(_) => Some(1.0),
                Err(_) => None,
            };
        }
        if self.phase_total > 1 {
            let sub = self.sub_phase_ratio().unwrap_or(0.0);
            return Some(
                ((self.phase_index.saturating_sub(1) as f64 + sub) / self.phase_total as f64)
                    .clamp(0.0, 1.0),
            );
        }
        self.sub_phase_ratio()
    }

    /// The transfer most worth showing: a live one if any, otherwise the last.
    pub fn current_transfer(&self) -> Option<&TransferInfo> {
        self.transfers
            .values()
            .filter(|info| !info.done)
            .max_by_key(|info| info.at)
            .or(self.latest.as_ref())
    }

    pub fn tick(&mut self, dt: f64) {
        let target = self.target_ratio().unwrap_or(self.display_ratio);
        self.display_ratio += (target - self.display_ratio) * (dt * 9.0).min(1.0);
        if matches!(self.finished, Some(Ok(_))) {
            self.display_ratio += (1.0 - self.display_ratio) * (dt * 6.0).min(1.0);
        }

        let now = Instant::now();
        let elapsed = now.duration_since(self.last_rate_at);
        if elapsed >= Duration::from_millis(500) {
            let delta = self.total_bytes.saturating_sub(self.last_rate_bytes);
            self.rate = delta as f64 / elapsed.as_secs_f64().max(0.001);
            if self.rate > self.peak_rate {
                self.peak_rate = self.rate;
            }
            self.last_rate_at = now;
            self.last_rate_bytes = self.total_bytes;
            self.rate_history
                .push_back((self.rate / 1024.0).min(1_000_000.0) as u64);
            while self.rate_history.len() > 40 {
                self.rate_history.pop_front();
            }
        }
    }

    pub fn add_log(&mut self, level: LogLevel, text: String) {
        self.log_tail.push_back((level, text));
        while self.log_tail.len() > 3 {
            self.log_tail.pop_front();
        }
    }

    pub fn retry_target(&self) -> Option<&str> {
        if matches!(self.finished, Some(Err(_))) {
            self.retry_version.as_deref()
        } else {
            None
        }
    }

    pub fn is_running(&self) -> bool {
        self.finished.is_none()
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

#[derive(Clone, Default)]
pub struct Bootstrap {
    pub ram: Option<u32>,
    pub threads: Option<usize>,
    pub java: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub version: Option<String>,
    pub source: Option<SourceMode>,
    pub no_splash: bool,
    pub language: Option<String>,
    pub reduced_motion: bool,
    pub ux_mode: Option<String>,
    pub theme: Option<String>,
    pub max_speed: Option<u64>,
    pub chunked: Option<bool>,
}

pub struct App {
    pub launcher: MinecraftLauncher,
    pub game_dir: PathBuf,
    pub settings: Settings,
    pub screen: Screen,
    pub frame: u64,
    pub session_start: Instant,
    pub last_tick: Instant,
    /// Last key/mouse/paste/backend event; drives the idle animation freeze.
    pub last_activity: Instant,
    /// Ambient animation clock is pinned here while the UI is idle to avoid
    /// streaming a full-screen diff over slow terminals for no reason.
    pub anim_frozen_at: Option<f64>,
    pub quit: bool,
    pub modal: Option<Modal>,
    pub search: SearchState,
    pub splash_until: Option<Instant>,
    pub show_job_panel: bool,
    pub job: Option<JobView>,
    pub versions: Vec<VersionRow>,
    selection_required: bool,
    loaded_instance: Option<String>,
    log_target: Option<String>,
    pub version_sel: usize,
    pub version_state: ListState,
    pub mods: Vec<ModRow>,
    pub mod_sel: usize,
    pub mod_state: ListState,
    pub content_kind: ContentKind,
    pub saves: Vec<crate::content::SaveEntry>,
    pub save_sel: usize,
    pub save_state: ListState,
    pub resourcepacks: Vec<crate::content::ResourcePackEntry>,
    pub pack_sel: usize,
    pub pack_state: ListState,
    pub shaders: Vec<ShaderEntry>,
    pub shader_sel: usize,
    pub shader_state: ListState,
    /// Cached Iris/OptiFine detection for the active instance so render never
    /// touches the filesystem or locks on every frame.
    pub shader_loaders: crate::content::ShaderLoaderStatus,
    pending_shader_loader: Option<(String, ShaderSupport)>,
    pub versions_filter: TextInput,
    pub versions_filtering: bool,
    pub mods_filter: TextInput,
    pub mods_filtering: bool,
    pub log_filter: TextInput,
    pub log_filtering: bool,
    /// 0 = All, 1 = Warn+, 2 = Error only
    pub log_min_level: u8,
    pub accounts: Vec<AccountRow>,
    pub account_sel: usize,
    pub account_state: ListState,
    pub settings_cursor: usize,
    pub settings_saved_at: Option<Instant>,
    /// A malformed config is never replaced until the user explicitly edits or
    /// saves preferences.
    settings_autosave_blocked: bool,
    pub logs: Vec<LogLine>,
    pub log_offset: usize,
    pub log_follow: bool,
    pub toasts: VecDeque<Toast>,
    pub particles: Vec<Particle>,
    pub remote_versions: Option<Vec<PickerItem>>,
    pub java_path: Option<String>,
    pub java_major: Option<u32>,
    pub java_probing: bool,
    /// Mod updates found by the last check, keyed by on-disk filename.
    pub mod_updates: Vec<crate::update::ModUpdate>,
    pub updates_request: u64,
    pub updates_loading: bool,
    pending_update_apply: bool,
    /// Context for the rename/copy/export/instance-config input dialogs.
    rename_source: Option<String>,
    copy_source: Option<String>,
    export_source: Option<String>,
    config_target: Option<String>,
    option_target_version: Option<String>,
    option_target_key: Option<String>,
    /// Crash analysis produced by the last failed launch, replayed in Activity.
    pending_diagnosis: Option<crate::diagnose::Diagnosis>,
    /// Tools & Maintenance screen state.
    pub tools_cursor: usize,
    pub doctor_report: Option<crate::maintenance::Report>,
    pub doctor_loading: bool,
    pub speedtest_results: Vec<crate::http::MirrorBenchmark>,
    pub speedtest_recommended: Option<String>,
    pub speedtest_loading: bool,
    pub prune_plan: Option<crate::maintenance::PrunePlan>,
    pub prune_loading: bool,
    pub last_diagnosis: Option<crate::diagnose::Diagnosis>,
    pub server_pings: Vec<crate::servers::ServerPingEntry>,
    pub server_ping_loading: bool,
    pub server_sel: usize,
    pub game_log: Option<crate::diagnose::InstanceLogSnapshot>,
    pub game_log_loading: bool,
    pub game_log_errors_only: bool,
    pub game_log_scroll: usize,
    pub disk_stats: Option<crate::maintenance::DiskStats>,
    pub disk_stats_loading: bool,
    /// Cached physical host RAM in MiB so rendering never probes the OS per frame.
    pub host_memory_mb: Option<u64>,
    pub next_job_id: u64,
    pub next_request_id: u64,
    pub manifest_request: u64,
    pub tx: EventSender,
    pub pending_activate: Option<String>,
    pub pending_loader: Option<String>,
    last_click: Option<(MouseAction, Instant)>,
}

impl App {
    pub fn lang(&self) -> Lang {
        Lang::from_code(&self.settings.language)
    }

    pub fn ux_mode(&self) -> UxMode {
        self.settings.ux_mode_enum()
    }

    pub fn theme_id(&self) -> ThemeId {
        self.settings.theme_id()
    }

    pub fn new(launcher: MinecraftLauncher, tx: EventSender, bootstrap: Bootstrap) -> Self {
        let game_dir = launcher.game_dir.clone();
        let (mut settings, warning) = Settings::load(&Settings::path(&game_dir));
        if let Some(ram) = bootstrap.ram {
            settings.ram_mb = ram;
        }
        if let Some(threads) = bootstrap.threads {
            settings.threads = threads;
        }
        if let Some(java) = bootstrap.java {
            settings.java = java;
        }
        if let Some(width) = bootstrap.width {
            settings.width = width;
        }
        if let Some(height) = bootstrap.height {
            settings.height = height;
        }
        if let Some(source) = bootstrap.source {
            settings.set_source_mode(source);
        }
        if let Some(mode) = bootstrap.ux_mode {
            settings.ux_mode = mode;
        }
        if let Some(language) = bootstrap.language {
            settings.language = language;
        }
        settings.reduced_motion |= bootstrap.reduced_motion;
        if let Some(theme) = bootstrap.theme {
            settings.theme = theme;
        }
        if let Some(max_speed) = bootstrap.max_speed {
            settings.max_speed_bps = max_speed;
        }
        if let Some(chunked) = bootstrap.chunked {
            settings.chunked_download = chunked;
        }
        settings.normalize();
        http::set_source_mode(settings.source_mode());
        http::set_max_speed(settings.max_speed_bps);
        http::set_chunked_download(settings.chunked_download);
        theme::set_theme(settings.theme_id());

        let now = Instant::now();
        let splash = settings.splash
            && !settings.reduced_motion
            && !bootstrap.no_splash
            && settings.ux_mode_enum() != UxMode::Expert;
        let host_memory_mb = crate::util::system_memory_mb();
        let mut app = Self {
            launcher,
            game_dir,
            settings,
            screen: Screen::Dashboard,
            frame: 0,
            session_start: now,
            last_tick: now,
            last_activity: now,
            anim_frozen_at: None,
            quit: false,
            modal: None,
            search: SearchState::default(),
            splash_until: splash.then_some(now + Duration::from_millis(SPLASH_MS)),
            show_job_panel: true,
            job: None,
            versions: Vec::new(),
            selection_required: false,
            loaded_instance: None,
            log_target: None,
            version_sel: 0,
            version_state: ListState::default(),
            mods: Vec::new(),
            mod_sel: 0,
            mod_state: ListState::default(),
            content_kind: ContentKind::Saves,
            saves: Vec::new(),
            save_sel: 0,
            save_state: ListState::default(),
            resourcepacks: Vec::new(),
            pack_sel: 0,
            pack_state: ListState::default(),
            shaders: Vec::new(),
            shader_sel: 0,
            shader_state: ListState::default(),
            shader_loaders: crate::content::ShaderLoaderStatus::default(),
            pending_shader_loader: None,
            versions_filter: TextInput::new("").with_max_chars(64),
            versions_filtering: false,
            mods_filter: TextInput::new("").with_max_chars(64),
            mods_filtering: false,
            log_filter: TextInput::new("").with_max_chars(64),
            log_filtering: false,
            log_min_level: 0,
            accounts: Vec::new(),
            account_sel: 0,
            account_state: ListState::default(),
            settings_cursor: 0,
            settings_saved_at: None,
            settings_autosave_blocked: warning.is_some(),
            logs: Vec::new(),
            log_offset: 0,
            log_follow: true,
            toasts: VecDeque::new(),
            particles: Vec::new(),
            remote_versions: None,
            java_path: None,
            java_major: None,
            java_probing: true,
            mod_updates: Vec::new(),
            updates_request: 0,
            updates_loading: false,
            pending_update_apply: false,
            rename_source: None,
            copy_source: None,
            export_source: None,
            config_target: None,
            option_target_version: None,
            option_target_key: None,
            pending_diagnosis: None,
            tools_cursor: 0,
            doctor_report: None,
            doctor_loading: false,
            speedtest_results: Vec::new(),
            speedtest_recommended: None,
            speedtest_loading: false,
            prune_plan: None,
            prune_loading: false,
            last_diagnosis: None,
            server_pings: Vec::new(),
            server_ping_loading: false,
            server_sel: 0,
            game_log: None,
            game_log_loading: false,
            game_log_errors_only: false,
            game_log_scroll: 0,
            disk_stats: None,
            disk_stats_loading: false,
            host_memory_mb,
            next_job_id: 1,
            next_request_id: 1,
            manifest_request: 0,
            tx: tx.clone(),
            pending_activate: None,
            pending_loader: None,
            last_click: None,
        };
        let lang = app.lang();
        app.add_log(
            LogLevel::Info,
            lang.pick("Hot-RS-Launcher TUI ready", "Hot-RS-Launcher TUI 已就绪"),
        );
        app.add_log(
            LogLevel::Debug,
            if lang == Lang::Chinese {
                format!("游戏目录：{}", app.game_dir.display())
            } else {
                format!("Game directory: {}", app.game_dir.display())
            },
        );
        if let Some(warning) = warning {
            app.add_log(LogLevel::Warn, warning.clone());
            app.toast(
                LogLevel::Warn,
                if lang == Lang::Chinese {
                    format!("配置警告：{warning}")
                } else {
                    warning
                },
            );
        }
        app.refresh_local();
        if let Some(version) = bootstrap.version {
            if app.versions.iter().any(|row| row.id == version) {
                if app.settings.active_version.as_ref() != Some(&version) {
                    app.settings.active_loader = None;
                }
                app.settings.active_version = Some(version.clone());
                app.save_settings_silent();
                app.refresh_local();
                if let Some(index) = app.versions.iter().position(|row| row.id == version) {
                    app.version_sel = index;
                    app.version_state.select(Some(index));
                }
            } else {
                app.add_log(
                    LogLevel::Warn,
                    if app.lang() == Lang::Chinese {
                        format!("请求的版本 {version} 尚未安装")
                    } else {
                        format!("Requested version {version} is not installed")
                    },
                );
                app.toast(
                    LogLevel::Warn,
                    if app.lang() == Lang::Chinese {
                        format!("Minecraft {version} 尚未安装")
                    } else {
                        format!("Minecraft {version} is not installed")
                    },
                );
            }
        }
        app.add_log(
            LogLevel::Info,
            if app.lang() == Lang::Chinese {
                let source = match app.settings.source.as_str() {
                    "official" => "官方",
                    "bmcl" => "BMCLAPI",
                    _ => "自动",
                };
                format!("已安装 {} 个版本 · 下载源 {source}", app.versions.len())
            } else {
                format!(
                    "{} version(s) installed · source {}",
                    app.versions.len(),
                    app.settings.source
                )
            },
        );
        jobs::start_java_probe(tx);
        app
    }

    // ── local data ────────────────────────────────────────────────

    pub fn refresh_local(&mut self) {
        use rayon::prelude::*;

        let previous_sel = self
            .versions
            .get(self.version_sel)
            .map(|row| row.id.clone());
        let installed = ModManager::list_installed_versions(&self.game_dir);
        let mut valid_ids = Vec::with_capacity(installed.len());
        let mut skipped_invalid = 0usize;
        for id in installed.into_iter().rev() {
            if crate::selection::check(&self.game_dir, &id).is_err() {
                skipped_invalid += 1;
                continue;
            }
            valid_ids.push(id);
        }
        let game_dir = self.game_dir.clone();
        let rows: Vec<VersionRow> = valid_ids
            .par_iter()
            .map(|id| {
                let version_dir = game_dir.join("versions").join(id);
                let jar = version_dir.join(format!("{id}.jar"));
                let jar_size = jar.metadata().map(|m| m.len()).unwrap_or(0);
                // Read instance.json once and reuse its base version for loader lookups.
                let marker = InstanceManager::new(&game_dir).read_config(id);
                let base = marker
                    .base
                    .as_deref()
                    .filter(|b| *b != id.as_str())
                    .map(String::from)
                    .unwrap_or_else(|| id.clone());
                let mut loaders = Vec::new();
                for (loader, label) in [
                    ("fabric", "Fabric"),
                    ("quilt", "Quilt"),
                    ("neoforge", "NeoForge"),
                    ("forge", "Forge"),
                ] {
                    if crate::instance::loader_profile_path_with_base(
                        &game_dir,
                        loader,
                        id,
                        marker.base.as_deref(),
                    )
                    .is_some()
                    {
                        loaders.push(label.to_string());
                    }
                }
                let (mods_enabled, mods_disabled) = ModManager::new(&game_dir).mod_counts(id);
                let metadata = std::fs::read(version_dir.join(format!("{id}.json")))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
                let kind = metadata
                    .as_ref()
                    .and_then(|value| value["type"].as_str().map(String::from))
                    .map(|value| theme::one_line(&value, 24))
                    .unwrap_or_else(|| "release".into());
                let java_major = metadata
                    .as_ref()
                    .and_then(|value| value["javaVersion"]["majorVersion"].as_u64())
                    .map(|value| value as u32);
                let age = std::fs::metadata(&version_dir)
                    .and_then(|meta| meta.modified())
                    .ok()
                    .and_then(|modified| SystemTime::now().duration_since(modified).ok());
                let has_overrides = marker.has_overrides();
                let override_summary = if has_overrides {
                    let mut parts = Vec::new();
                    if let Some(ram) = marker.ram_mb {
                        parts.push(format!("{ram}M"));
                    }
                    if let Some(gc) = marker.gc.as_deref() {
                        parts.push(format!("gc:{gc}"));
                    }
                    if marker.fullscreen == Some(true) {
                        parts.push("fullscreen".into());
                    }
                    if let Some(server) = marker.server.as_deref() {
                        parts.push(format!("@{server}"));
                    }
                    if marker.java.is_some() {
                        parts.push("java".into());
                    }
                    if !parts.is_empty() {
                        Some(parts.join(" · "))
                    } else {
                        Some("custom".into())
                    }
                } else {
                    None
                };
                VersionRow {
                    id: id.clone(),
                    kind,
                    jar_size,
                    total_size: crate::instance::cached_dir_size(&version_dir),
                    base,
                    java_major,
                    loaders,
                    mods_enabled,
                    mods_disabled,
                    age,
                    play_time_secs: marker.play_time_secs,
                    launch_count: marker.launch_count,
                    has_overrides,
                    override_summary,
                    server: marker.server,
                    notes: marker.notes,
                }
            })
            .collect();
        self.versions = rows;
        if skipped_invalid > 0 {
            self.add_log(
                LogLevel::Warn,
                if self.lang() == Lang::Chinese {
                    format!("已跳过 {skipped_invalid} 个无效版本目录名")
                } else {
                    format!("Skipped {skipped_invalid} invalid version directory name(s)")
                },
            );
        }

        if let Some(active) = self.settings.active_version.as_deref() {
            self.selection_required = !self.versions.iter().any(|row| row.id == active);
            if self.selection_required {
                let message = if self.lang() == Lang::Chinese {
                    format!("实例 {active} 不可用，按 F6 重新选择")
                } else {
                    format!("{active} unavailable · F6 to choose an instance")
                };
                self.log_and_toast(LogLevel::Warn, message);
                self.settings.active_version = None;
                self.settings.active_loader = None;
            }
        }
        if self.versions.is_empty() {
            self.version_sel = 0;
            self.version_state = ListState::default();
        } else {
            if self.settings.active_version.is_none() && !self.selection_required {
                // An automatic choice stays local until the user explicitly selects it.
                self.settings.active_loader = None;
                self.settings.active_version = Some(self.versions[0].id.clone());
            }
            self.version_sel = previous_sel
                .and_then(|id| self.versions.iter().position(|row| row.id == id))
                .or_else(|| {
                    self.settings
                        .active_version
                        .as_deref()
                        .and_then(|active| self.versions.iter().position(|row| row.id == active))
                })
                .unwrap_or(0)
                .min(self.versions.len().saturating_sub(1));
            self.version_state = ListState::default();
            self.version_state.select(Some(self.version_sel));
        }

        if let Some(preference) = self.settings.active_loader.as_deref() {
            let label = loader_label(preference);
            let still_installed = self
                .settings
                .active_version
                .as_deref()
                .and_then(|active| self.versions.iter().find(|row| row.id == active))
                .is_some_and(|row| {
                    row.loaders
                        .iter()
                        .any(|value| value.eq_ignore_ascii_case(label))
                });
            if !still_installed {
                self.settings.active_loader = None;
                self.save_settings_silent();
            }
        }

        self.refresh_mods();
        self.refresh_content();
        self.refresh_accounts();
        if let Some(remote) = self.remote_versions.as_mut() {
            let installed: HashSet<&str> = self.versions.iter().map(|v| v.id.as_str()).collect();
            for item in remote.iter_mut() {
                item.installed = installed.contains(item.id.as_str());
            }
        }
        self.sync_filtered_selection();
    }

    pub fn refresh_mods(&mut self) {
        use rayon::prelude::*;

        if self.loaded_instance != self.settings.active_version {
            self.loaded_instance = self.settings.active_version.clone();
            self.mods.clear();
            self.mod_sel = 0;
            self.mods_filter.clear();
            self.mods_filtering = false;
            self.save_sel = 0;
            self.pack_sel = 0;
            self.shader_sel = 0;
            self.mod_updates.clear();
            self.updates_request = self.updates_request.wrapping_add(1);
            self.updates_loading = false;
            self.game_log = None;
            self.game_log_scroll = 0;
            self.game_log_loading = false;
            self.log_target = None;
        }
        let previous = self.mods.get(self.mod_sel).map(|row| row.file.clone());
        self.mods.clear();
        if let Some(version) = self.settings.active_version.as_deref() {
            let manager = ModManager::new(&self.game_dir);
            let mods_dir = manager.mods_dir(version);
            let listed = manager.list_mods(version);
            self.mods = listed
                .into_par_iter()
                .map(|(name, enabled, size)| {
                    let file = if enabled {
                        name.clone()
                    } else {
                        format!("{name}.disabled")
                    };
                    let meta = crate::mod_manager::read_mod_meta(&mods_dir.join(&file));
                    ModRow {
                        display: theme::one_line(&name, 200),
                        file,
                        enabled,
                        size,
                        update: None,
                        meta,
                    }
                })
                .collect();
            self.shader_loaders =
                crate::content::ContentManager::new(&self.game_dir).refresh_shader_status(version);
        } else {
            self.shader_loaders = crate::content::ShaderLoaderStatus::default();
        }
        let mut updates = HashMap::with_capacity(self.mod_updates.len());
        for update in &self.mod_updates {
            if let Some(name) = update.file.file_name().and_then(|n| n.to_str()) {
                updates.entry(name).or_insert(&update.latest);
            }
        }
        for row in &mut self.mods {
            row.update = updates.get(row.file.as_str()).copied().cloned();
        }
        self.mods
            .sort_by_cached_key(|m| (!m.enabled, m.display.to_lowercase()));
        if let Some(row) = self
            .versions
            .iter_mut()
            .find(|v| Some(&v.id) == self.settings.active_version.as_ref())
        {
            row.mods_enabled = self.mods.iter().filter(|m| m.enabled).count();
            row.mods_disabled = self.mods.len() - row.mods_enabled;
        }
        self.mod_sel = previous
            .and_then(|file| self.mods.iter().position(|row| row.file == file))
            .unwrap_or(0)
            .min(self.mods.len().saturating_sub(1));
        self.mod_state = ListState::default();
        if !self.mods.is_empty() {
            self.mod_state.select(Some(self.mod_sel));
        }
        self.sync_filtered_selection();
    }

    /// Reload worlds and resource packs for the active instance.
    pub fn refresh_content(&mut self) {
        let manager = crate::content::ContentManager::new(&self.game_dir);
        let version = self.settings.active_version.clone();
        self.saves = version
            .as_deref()
            .map(|id| manager.list_saves(id))
            .unwrap_or_default();
        self.resourcepacks = version
            .as_deref()
            .map(|id| manager.list_resourcepacks(id))
            .unwrap_or_default();
        self.shaders = version
            .as_deref()
            .map(|id| manager.list_shaders(id))
            .unwrap_or_default();
        self.shader_loaders = version
            .as_deref()
            .map(|id| manager.shader_loader_status(id))
            .unwrap_or_default();

        self.save_sel = self.save_sel.min(self.saves.len().saturating_sub(1));
        self.save_state = ListState::default();
        if !self.saves.is_empty() {
            self.save_state.select(Some(self.save_sel));
        }
        self.pack_sel = self
            .pack_sel
            .min(self.resourcepacks.len().saturating_sub(1));
        self.pack_state = ListState::default();
        if !self.resourcepacks.is_empty() {
            self.pack_state.select(Some(self.pack_sel));
        }
        self.shader_sel = self.shader_sel.min(self.shaders.len().saturating_sub(1));
        self.shader_state = ListState::default();
        if !self.shaders.is_empty() {
            self.shader_state.select(Some(self.shader_sel));
        }
    }

    pub fn selected_save(&self) -> Option<&crate::content::SaveEntry> {
        self.saves.get(self.save_sel)
    }

    pub fn selected_resourcepack(&self) -> Option<&crate::content::ResourcePackEntry> {
        self.resourcepacks.get(self.pack_sel)
    }

    pub fn selected_shader(&self) -> Option<&ShaderEntry> {
        self.shaders.get(self.shader_sel)
    }

    pub fn refresh_accounts(&mut self) {
        let previous = self
            .accounts
            .get(self.account_sel)
            .map(|row| row.key.clone());
        self.accounts.clear();
        match AccountManager::public_metadata(&self.game_dir) {
            Ok(data) => {
                let default_key = data["default"].as_str().unwrap_or("").to_string();
                if let Some(map) = data["accounts"].as_object() {
                    for (key, value) in map {
                        if !value.is_object() {
                            continue;
                        }
                        self.accounts.push(AccountRow {
                            provider: value["provider"].as_str().map(|v| theme::one_line(v, 256)),
                            key: key.clone(),
                            kind: value["type"]
                                .as_str()
                                .unwrap_or(if key == "msa" { "msa" } else { "offline" })
                                .to_string(),
                            username: theme::one_line(
                                value["username"].as_str().unwrap_or("?"),
                                32,
                            ),
                            uuid: theme::one_line(value["uuid"].as_str().unwrap_or(""), 64),
                            expires_at: value["expires_at"].as_f64(),
                            default: *key == default_key
                                || (default_key.is_empty()
                                    && (key == "msa"
                                        || (key == "offline" && !map.contains_key("msa")))),
                        });
                    }
                }
                self.accounts.sort_by(|a, b| {
                    b.default
                        .cmp(&a.default)
                        .then_with(|| a.kind.cmp(&b.kind))
                        .then_with(|| a.username.cmp(&b.username))
                });
                self.account_sel = previous
                    .and_then(|key| self.accounts.iter().position(|row| row.key == key))
                    .or_else(|| self.accounts.iter().position(|row| row.default))
                    .unwrap_or(0)
                    .min(self.accounts.len().saturating_sub(1));
                self.account_state = ListState::default();
                if !self.accounts.is_empty() {
                    self.account_state.select(Some(self.account_sel));
                }
            }
            Err(error) => {
                let prefix = self.lang().pick("Account metadata", "账号元数据");
                self.add_log(LogLevel::Warn, format!("{prefix}: {error}"));
            }
        }
    }

    pub fn active_loader(&self) -> Option<String> {
        let active = self.settings.active_version.as_deref()?;
        let row = self.versions.iter().find(|row| row.id == active)?;
        if let Some(preference) = self.settings.active_loader.as_deref() {
            let label = loader_label(preference);
            if row
                .loaders
                .iter()
                .any(|value| value.eq_ignore_ascii_case(label))
            {
                return Some(label.to_string());
            }
        }
        row.loaders.first().cloned()
    }

    /// The lowercase loader id expected by the CLI and launcher core.
    pub fn active_loader_id(&self) -> Option<String> {
        self.active_loader()
            .map(|label| loader_id(&label).to_string())
    }

    fn loader_installed(&self, loader: &str) -> bool {
        let Some(active) = self.settings.active_version.as_deref() else {
            return false;
        };
        let label = loader_label(loader);
        self.versions
            .iter()
            .find(|row| row.id == active)
            .is_some_and(|row| {
                row.loaders
                    .iter()
                    .any(|value| value.eq_ignore_ascii_case(label))
            })
    }

    pub fn current_version(&self) -> Option<&VersionRow> {
        let active = self.settings.active_version.as_deref()?;
        self.versions.iter().find(|row| row.id == active)
    }

    pub fn selected_version(&self) -> Option<&VersionRow> {
        self.versions.get(self.version_sel)
    }

    pub fn selected_mod(&self) -> Option<&ModRow> {
        self.mods.get(self.mod_sel)
    }

    pub fn filtered_version_indices(&self) -> Vec<usize> {
        let query = self.versions_filter.value().trim().to_ascii_lowercase();
        if query.is_empty() {
            return (0..self.versions.len()).collect();
        }
        self.versions
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.id.to_ascii_lowercase().contains(&query)
                    || row.base.to_ascii_lowercase().contains(&query)
                    || row.kind.to_ascii_lowercase().contains(&query)
                    || row
                        .loaders
                        .iter()
                        .any(|l| l.to_ascii_lowercase().contains(&query))
                    || row
                        .notes
                        .as_deref()
                        .is_some_and(|n| n.to_ascii_lowercase().contains(&query))
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn filtered_mod_indices(&self) -> Vec<usize> {
        let query = self.mods_filter.value().trim().to_ascii_lowercase();
        if query.is_empty() {
            return (0..self.mods.len()).collect();
        }
        self.mods
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.display.to_ascii_lowercase().contains(&query)
                    || row.file.to_ascii_lowercase().contains(&query)
                    || row.meta.as_ref().is_some_and(|m| {
                        m.id.as_deref()
                            .is_some_and(|id| id.to_ascii_lowercase().contains(&query))
                            || m.name
                                .as_deref()
                                .is_some_and(|name| name.to_ascii_lowercase().contains(&query))
                            || m.authors
                                .iter()
                                .any(|a| a.to_ascii_lowercase().contains(&query))
                    })
                    || (query == "enabled" && row.enabled)
                    || (query == "disabled" && !row.enabled)
                    || (query == "update" && row.update.is_some())
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn filtered_log_indices(&self) -> Vec<usize> {
        let query = self.log_filter.value().trim().to_ascii_lowercase();
        self.logs
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                let level_ok = match self.log_min_level {
                    1 => matches!(entry.level, LogLevel::Warn | LogLevel::Error),
                    2 => entry.level == LogLevel::Error,
                    _ => true,
                };
                level_ok && (query.is_empty() || entry.text.to_ascii_lowercase().contains(&query))
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    pub fn sync_filtered_selection(&mut self) {
        let v_idx = self.filtered_version_indices();
        if v_idx.is_empty() {
            self.version_state.select(None);
        } else if let Some(pos) = v_idx.iter().position(|idx| *idx == self.version_sel) {
            self.version_state.select(Some(pos));
        } else {
            self.version_sel = v_idx[0];
            self.version_state.select(Some(0));
        }

        let m_idx = self.filtered_mod_indices();
        if m_idx.is_empty() {
            self.mod_state.select(None);
        } else if let Some(pos) = m_idx.iter().position(|idx| *idx == self.mod_sel) {
            self.mod_state.select(Some(pos));
        } else {
            self.mod_sel = m_idx[0];
            self.mod_state.select(Some(0));
        }
    }

    fn move_filtered_version(&mut self, delta: isize) {
        let visible = self.filtered_version_indices();
        if visible.is_empty() {
            self.version_state.select(None);
            return;
        }
        let pos = visible
            .iter()
            .position(|idx| *idx == self.version_sel)
            .unwrap_or(0);
        let next = (pos as isize + delta).clamp(0, visible.len() as isize - 1) as usize;
        self.version_sel = visible[next];
        self.version_state.select(Some(next));
    }

    fn move_filtered_mod(&mut self, delta: isize) {
        let visible = self.filtered_mod_indices();
        if visible.is_empty() {
            self.mod_state.select(None);
            return;
        }
        let pos = visible
            .iter()
            .position(|idx| *idx == self.mod_sel)
            .unwrap_or(0);
        let next = (pos as isize + delta).clamp(0, visible.len() as isize - 1) as usize;
        self.mod_sel = visible[next];
        self.mod_state.select(Some(next));
    }

    pub(super) fn inline_filter_active(&self) -> bool {
        (self.screen == Screen::Versions && self.versions_filtering)
            || (self.screen == Screen::Mods && self.mods_filtering)
            || (self.screen == Screen::Logs && self.log_filtering)
    }

    fn handle_inline_filter_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Enter => match self.screen {
                Screen::Versions => self.versions_filtering = false,
                Screen::Mods => self.mods_filtering = false,
                Screen::Logs => self.log_filtering = false,
                _ => {}
            },
            KeyCode::Esc => match self.screen {
                Screen::Versions => {
                    self.versions_filter.clear();
                    self.versions_filtering = false;
                    self.sync_filtered_selection();
                }
                Screen::Mods => {
                    self.mods_filter.clear();
                    self.mods_filtering = false;
                    self.sync_filtered_selection();
                }
                Screen::Logs => {
                    self.log_filter.clear();
                    self.log_filtering = false;
                    self.log_offset = 0;
                    self.log_follow = true;
                }
                _ => {}
            },
            KeyCode::Up => match self.screen {
                Screen::Versions => self.move_filtered_version(-1),
                Screen::Mods => self.move_filtered_mod(-1),
                Screen::Logs => {
                    let count = self.filtered_log_indices().len();
                    self.log_follow = false;
                    self.log_offset = (self.log_offset + 1).min(count.saturating_sub(1));
                }
                _ => {}
            },
            KeyCode::Down => match self.screen {
                Screen::Versions => self.move_filtered_version(1),
                Screen::Mods => self.move_filtered_mod(1),
                Screen::Logs => {
                    self.log_offset = self.log_offset.saturating_sub(1);
                    if self.log_offset == 0 {
                        self.log_follow = true;
                    }
                }
                _ => {}
            },
            other => {
                let input = match self.screen {
                    Screen::Versions => &mut self.versions_filter,
                    Screen::Mods => &mut self.mods_filter,
                    Screen::Logs => &mut self.log_filter,
                    _ => return,
                };
                match other {
                    KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        input.clear();
                    }
                    KeyCode::Char(ch) if text_modifier(key.modifiers) => input.insert_char(ch),
                    KeyCode::Backspace => input.backspace(),
                    KeyCode::Delete => input.delete(),
                    KeyCode::Left => input.left(),
                    KeyCode::Right => input.right(),
                    KeyCode::Home => input.home(),
                    KeyCode::End => input.end(),
                    _ => return,
                }
                match self.screen {
                    Screen::Versions | Screen::Mods => self.sync_filtered_selection(),
                    Screen::Logs => {
                        self.log_offset = 0;
                        self.log_follow = true;
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn selected_account(&self) -> Option<&AccountRow> {
        self.accounts.get(self.account_sel)
    }

    fn account_for(&self, id: Option<&str>) -> Option<&AccountRow> {
        self.accounts
            .iter()
            .find(|r| r.kind == "yggdrasil" && r.key.strip_prefix("ygg:") == id && id.is_some())
            .or_else(|| {
                self.accounts
                    .iter()
                    .find(|r| r.default && r.kind != "yggdrasil")
            })
            .or_else(|| self.accounts.iter().find(|r| r.kind != "yggdrasil"))
    }
    pub fn current_account(&self) -> Option<&AccountRow> {
        self.account_for(self.settings.active_version.as_deref())
    }

    // ── settings ──────────────────────────────────────────────────

    pub fn save_settings(&mut self) {
        self.settings_autosave_blocked = false;
        match self.settings.save(&Settings::path(&self.game_dir)) {
            Ok(()) => {
                self.settings_saved_at = Some(Instant::now());
                self.toast(
                    LogLevel::Ok,
                    self.lang().pick("Settings saved", "设置已保存"),
                );
            }
            Err(error) => self.toast(LogLevel::Error, error),
        }
    }

    fn save_settings_silent(&mut self) {
        if self.settings_autosave_blocked {
            return;
        }
        if let Err(error) = self.settings.save(&Settings::path(&self.game_dir)) {
            self.add_log(LogLevel::Warn, error);
        } else {
            self.settings_saved_at = Some(Instant::now());
        }
    }

    pub fn settings_adjust(&mut self, direction: i32) {
        let direction = direction.signum();
        match self.settings_cursor {
            0 => {
                self.settings.language = self.lang().next().code().into();
            }
            1 => {
                let next = (self.settings.ram_mb as i64 + direction as i64 * 512).clamp(
                    crate::util::MIN_RAM_MB as i64,
                    crate::util::MAX_RAM_MB as i64,
                ) as u32;
                self.settings.ram_mb = next;
            }
            2 => {
                const PRESETS: [u32; 6] = [0, 854, 1280, 1600, 1920, 2560];
                self.settings.width = cycle_preset(&PRESETS, self.settings.width, direction);
            }
            3 => {
                const PRESETS: [u32; 6] = [0, 480, 720, 900, 1080, 1440];
                self.settings.height = cycle_preset(&PRESETS, self.settings.height, direction);
            }
            4 => {
                self.settings.threads =
                    (self.settings.threads as i64 + direction as i64).clamp(1, 64) as usize;
            }
            5 => {
                let next = match (self.settings.source.as_str(), direction) {
                    ("auto", 1) => "official",
                    ("official", 1) => "bmcl",
                    ("bmcl", 1) => "auto",
                    ("auto", -1) => "bmcl",
                    ("official", -1) => "auto",
                    ("bmcl", -1) => "official",
                    _ => "auto",
                };
                self.settings.source = next.into();
                http::set_source_mode(self.settings.source_mode());
            }
            6 => {
                self.open_java_picker();
                return;
            }
            7 => {
                self.open_jvm_input();
                return;
            }
            8 => {
                const PRESETS: [&str; 6] = ["auto", "g1", "zgc", "parallel", "serial", "none"];
                let index = PRESETS
                    .iter()
                    .position(|preset| *preset == self.settings.gc)
                    .unwrap_or(0);
                let next = (index as i32 + direction).rem_euclid(PRESETS.len() as i32) as usize;
                self.settings.gc = PRESETS[next].into();
            }
            9 => self.settings.reduced_motion = !self.settings.reduced_motion,
            10 => self.settings.splash = !self.settings.splash,
            11 => {
                let next = if direction >= 0 {
                    self.ux_mode().next()
                } else {
                    self.ux_mode().prev()
                };
                self.settings.ux_mode = next.code().into();
            }
            12 => {
                let next = if direction >= 0 {
                    self.theme_id().next()
                } else {
                    self.theme_id().prev()
                };
                self.settings.theme = next.code().into();
                theme::set_theme(next);
            }
            13 => self.settings.fullscreen = !self.settings.fullscreen,
            14 => {
                const SPEEDS: [u64; 7] = [
                    0,
                    1024 * 1024,
                    2 * 1024 * 1024,
                    5 * 1024 * 1024,
                    10 * 1024 * 1024,
                    20 * 1024 * 1024,
                    50 * 1024 * 1024,
                ];
                let idx = SPEEDS
                    .iter()
                    .position(|speed| *speed == self.settings.max_speed_bps)
                    .unwrap_or(0);
                let next = (idx as i32 + direction).rem_euclid(SPEEDS.len() as i32) as usize;
                self.settings.max_speed_bps = SPEEDS[next];
                http::set_max_speed(self.settings.max_speed_bps);
            }
            15 => {
                self.settings.chunked_download = !self.settings.chunked_download;
                http::set_chunked_download(self.settings.chunked_download);
            }
            _ => {}
        }
        self.settings.normalize();
        self.settings_autosave_blocked = false;
        self.save_settings_silent();
    }

    pub fn settings_activate(&mut self) {
        match self.settings_cursor {
            0 => {
                self.settings_adjust(1);
                let lang = self.lang();
                let message = lang.pick("Language: English", "语言：中文");
                self.toast(LogLevel::Info, message);
            }
            6 => self.open_java_picker(),
            7 => self.open_jvm_input(),
            8 => self.settings_adjust(1),
            9 => {
                self.settings.reduced_motion = !self.settings.reduced_motion;
                if self.settings.reduced_motion {
                    self.particles.clear();
                }
                self.settings_autosave_blocked = false;
                self.save_settings_silent();
            }
            10 => {
                self.settings.splash = !self.settings.splash;
                self.settings_autosave_blocked = false;
                self.save_settings_silent();
            }
            11 => {
                self.settings_adjust(1);
                let lang = self.lang();
                let label = self.ux_mode().label(lang);
                self.toast(
                    LogLevel::Info,
                    if lang == Lang::Chinese {
                        format!("体验模式：{label}")
                    } else {
                        format!("Experience mode: {label}")
                    },
                );
            }
            12 => {
                self.settings_adjust(1);
                let lang = self.lang();
                let label = self.theme_id().label(lang);
                self.toast(
                    LogLevel::Info,
                    if lang == Lang::Chinese {
                        format!("配色主题：{label}")
                    } else {
                        format!("Theme: {label}")
                    },
                );
            }
            _ => self.settings_adjust(1),
        }
    }

    pub fn apply_auto_ram(&mut self) {
        let recommended = crate::util::recommended_ram_for_host(self.host_memory_mb);
        self.settings.ram_mb = recommended;
        self.settings.normalize();
        self.settings_autosave_blocked = false;
        self.save_settings_silent();
        let lang = self.lang();
        let label = self.settings.ram_label();
        self.log_and_toast(
            LogLevel::Ok,
            if lang == Lang::Chinese {
                format!("已按本机内存推荐设置内存：{label} ({recommended} MiB)")
            } else {
                format!("Recommended RAM applied: {label} ({recommended} MiB)")
            },
        );
    }

    pub fn cycle_ux_mode(&mut self) {
        let next = self.ux_mode().next();
        self.settings.ux_mode = next.code().into();
        self.settings.normalize();
        self.settings_autosave_blocked = false;
        self.save_settings_silent();
        let lang = self.lang();
        self.log_and_toast(
            LogLevel::Info,
            if lang == Lang::Chinese {
                format!("体验模式已切换：{}", next.label(lang))
            } else {
                format!("UX Mode: {}", next.label(lang))
            },
        );
    }

    pub fn cycle_theme(&mut self) {
        let next = self.theme_id().next();
        self.settings.theme = next.code().into();
        theme::set_theme(next);
        self.settings.normalize();
        self.settings_autosave_blocked = false;
        self.save_settings_silent();
        let lang = self.lang();
        self.log_and_toast(
            LogLevel::Info,
            if lang == Lang::Chinese {
                format!("配色主题已切换：{}", next.label(lang))
            } else {
                format!("Theme: {}", next.label(lang))
            },
        );
    }

    pub fn reset_settings(&mut self) {
        let active = self.settings.active_version.clone();
        self.settings = Settings::default();
        self.settings.active_version = active;
        http::set_source_mode(self.settings.source_mode());
        http::set_max_speed(self.settings.max_speed_bps);
        http::set_chunked_download(self.settings.chunked_download);
        theme::set_theme(self.settings.theme_id());
        self.settings_autosave_blocked = false;
        self.save_settings_silent();
        self.toast(
            LogLevel::Ok,
            self.lang()
                .pick("Settings restored to defaults", "设置已恢复默认值"),
        );
    }

    pub fn settings_labels(lang: Lang) -> [&'static str; SETTINGS_ROWS] {
        [
            lang.pick("Language", "界面语言"),
            lang.pick("Memory", "内存"),
            lang.pick("Window width", "窗口宽度"),
            lang.pick("Window height", "窗口高度"),
            lang.pick("Download threads", "下载线程"),
            lang.pick("Download source", "下载源"),
            lang.pick("Java runtime", "Java 运行时"),
            lang.pick("JVM arguments", "JVM 参数"),
            lang.pick("Garbage collector", "垃圾回收器"),
            lang.pick("Reduced motion", "减少动效"),
            lang.pick("Intro splash", "开场动画"),
            lang.pick("Experience mode", "体验模式"),
            lang.pick("Color theme", "配色主题"),
            lang.pick("Fullscreen", "全屏启动"),
            lang.pick("Speed limit", "下载限速"),
            lang.pick("Chunked download", "分片加速"),
        ]
    }

    // ── logging, toasts and effects ───────────────────────────────

    pub fn add_log(&mut self, level: LogLevel, text: impl Into<String>) {
        let text = theme::one_line(&text.into(), 4000);
        self.logs.push(LogLine {
            at: self.session_start.elapsed(),
            level,
            text,
        });
        if self.logs.len() > 800 {
            let overflow = self.logs.len() - 800;
            self.logs.drain(0..overflow);
            self.log_offset = self.log_offset.saturating_sub(overflow);
        }
        if self.log_follow {
            self.log_offset = 0;
        }
    }

    pub fn toast(&mut self, level: LogLevel, text: impl Into<String>) {
        let text = theme::one_line(&text.into(), 320);
        let ttl = match level {
            LogLevel::Error => Duration::from_secs(8),
            LogLevel::Warn => Duration::from_secs(6),
            _ => Duration::from_secs(4),
        };
        self.toasts.push_back(Toast {
            text,
            level,
            born: Instant::now(),
            ttl,
        });
        while self.toasts.len() > 4 {
            self.toasts.pop_front();
        }
    }

    fn log_and_toast(&mut self, level: LogLevel, text: impl Into<String>) {
        let text = text.into();
        self.add_log(level, text.clone());
        self.toast(level, text);
    }

    fn spawn_particles(&mut self, color: Color, amount: usize) {
        if self.settings.reduced_motion {
            return;
        }
        let glyphs = ['✦', '✧', '·', '◆', '●', '▪'];
        let mut seed = self.frame.wrapping_mul(6364136223846793005).wrapping_add(1);
        for _ in 0..amount {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let a = ((seed >> 33) % 1000) as f64 / 1000.0;
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let b = ((seed >> 33) % 1000) as f64 / 1000.0;
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let c = ((seed >> 33) % 1000) as f64 / 1000.0;
            let p = theme::palette();
            let color = match (seed % 4) as u8 {
                0 => color,
                1 => p.gold,
                2 => p.cyan,
                _ => p.lime,
            };
            let life = 0.9 + a * 1.1;
            self.particles.push(Particle {
                x: 0.5 + (b - 0.5) * 0.25,
                y: 0.55 + (c - 0.5) * 0.15,
                vx: (b - 0.5) * 0.9,
                vy: -0.35 - a * 0.75,
                life,
                max_life: life,
                glyph: glyphs[(seed >> 8) as usize % glyphs.len()],
                color,
            });
        }
        while self.particles.len() > 140 {
            self.particles.remove(0);
        }
    }

    pub fn tick(&mut self) {
        let now = Instant::now();
        if self.wants_fast_frames() {
            self.anim_frozen_at = None;
        } else if self.anim_frozen_at.is_none()
            && self.last_activity.elapsed() > Duration::from_secs(2)
        {
            self.anim_frozen_at = Some(self.session_start.elapsed().as_secs_f64());
        }
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f64()
            .clamp(0.0, 0.25);
        self.last_tick = now;
        self.frame = self.frame.wrapping_add(1);

        if let Some(job) = self.job.as_mut() {
            job.tick(dt);
        }
        if let Some(job) = self.job.as_ref() {
            // Successful jobs fade out quickly; failures stay long enough to
            // read. Either way the entry must eventually disappear, otherwise
            // `wants_fast_frames` would keep the UI at 30 FPS forever.
            let limit = if job.finished.as_ref().is_some_and(|result| result.is_ok()) {
                Duration::from_millis(2400)
            } else {
                Duration::from_millis(12_000)
            };
            if job.finished.is_some() && job.finished_at.is_some_and(|at| at.elapsed() > limit) {
                self.job = None;
            }
        }

        self.toasts
            .retain(|toast| toast.born.elapsed() < toast.ttl + Duration::from_millis(260));

        self.particles.retain_mut(|particle| {
            particle.life -= dt;
            if particle.life <= 0.0 {
                return false;
            }
            particle.x += particle.vx * dt;
            particle.y += particle.vy * dt;
            particle.vy += 0.85 * dt;
            particle.vx *= 1.0 - 0.35 * dt;
            (0.0..=1.0).contains(&particle.x) && particle.y < 1.2
        });

        if self.splash_until.is_some_and(|until| now >= until) {
            self.splash_until = None;
        }
    }

    pub fn splash_active(&self) -> bool {
        self.splash_until.is_some()
    }

    /// Record user or backend activity; ambient animation resumes immediately.
    pub fn note_activity(&mut self) {
        self.last_activity = Instant::now();
        self.anim_frozen_at = None;
    }

    /// Clock used by gradients, glows and particles. It stops while the UI is
    /// idle so unchanged screens stop producing terminal output.
    pub fn anim_time(&self) -> f64 {
        self.anim_frozen_at
            .unwrap_or_else(|| self.session_start.elapsed().as_secs_f64())
    }

    /// True while something on screen (splash, toasts, a running job) is
    /// animating. Idle screens otherwise drop to a slower redraw cadence so a
    /// continuously animated gradient does not stream a full-screen diff at
    /// 30 FPS over SSH for no reason.
    pub fn wants_fast_frames(&self) -> bool {
        self.splash_until.is_some()
            || self.job.as_ref().is_some_and(|job| {
                job.finished.is_none()
                    || job
                        .finished_at
                        .is_none_or(|at| at.elapsed() < Duration::from_millis(2400))
            })
            || self
                .toasts
                .iter()
                .any(|toast| toast.born.elapsed() < toast.ttl + Duration::from_millis(260))
    }

    pub fn skip_splash(&mut self) {
        self.splash_until = None;
    }

    pub fn should_quit(&self) -> bool {
        self.quit
    }

    pub fn job_status_label(&self) -> String {
        let lang = self.lang();
        match &self.job {
            Some(job) if job.is_running() && job.cancel_requested => lang
                .pick(
                    "CANCELLING · waiting for workers",
                    "正在取消 · 等待下载线程退出",
                )
                .into(),
            Some(job) if job.is_running() => theme::truncate_width(
                &format!(
                    "{} · {} · {}",
                    lang.pick("WORKING", "工作中"),
                    job.title,
                    i18n::localize_job_phase(lang, &job.phase_label)
                ),
                64,
            ),
            Some(job) => match &job.finished {
                Some(Ok(_)) => lang
                    .pick("COMPLETE · esc dismiss", "完成 · esc 关闭")
                    .into(),
                Some(Err(_)) => lang
                    .pick(
                        "FAILED · esc dismiss · l for details",
                        "失败 · esc 关闭 · l 查看详情",
                    )
                    .into(),
                None => lang.pick("WORKING", "工作中").into(),
            },
            None if self.search.open && self.search.detail.open => {
                lang.pick("DETAIL · Modrinth", "详情 · Modrinth").into()
            }
            None if self.search.open => lang.pick("SEARCH · Modrinth", "搜索 · Modrinth").into(),
            None if self.modal.is_some() => lang.pick("DIALOG", "对话框").into(),
            None => lang.pick("READY", "就绪").into(),
        }
    }

    pub fn job_status_color(&self) -> Color {
        let p = theme::palette();
        match &self.job {
            Some(job) if job.is_running() => p.gold,
            Some(job) => match &job.finished {
                Some(Ok(_)) => p.green,
                Some(Err(_)) => p.red,
                None => p.gold,
            },
            None if self.search.open => p.cyan,
            None if self.modal.is_some() => p.gold,
            None => p.green,
        }
    }

    // ── input handling ────────────────────────────────────────────

    pub fn handle_paste(&mut self, text: &str) {
        self.note_activity();
        if self.splash_active() {
            self.skip_splash();
        }
        let lang = self.lang();
        if let Some(modal) = self.modal.as_mut() {
            match modal {
                Modal::Input { input, action, .. } => {
                    let is_path_input = matches!(
                        action,
                        InputAction::ImportModpack
                            | InputAction::ImportAsset
                            | InputAction::ImportSave
                            | InputAction::ImportResourcePack
                            | InputAction::ImportShader
                            | InputAction::JavaPath
                            | InputAction::ExportModpack
                    );
                    if is_path_input {
                        if let Some(clean) = crate::asset_import::unwrap_single_dropped_path(text) {
                            input.insert_str(&clean);
                            return;
                        }
                    }
                    input.insert_str(text);
                }
                Modal::Picker(picker) => {
                    picker.input.insert_str(text);
                    picker.refilter();
                }
                Modal::CommandPalette(palette) => {
                    palette.input.insert_str(text);
                    palette.refilter(lang);
                }
                _ => {}
            }
            return;
        }
        if self.search.open && self.search.focus == SearchFocus::Input {
            self.search.input.insert_str(text);
            return;
        }
        if self.inline_filter_active() {
            match self.screen {
                Screen::Versions => {
                    self.versions_filter.insert_str(text);
                    self.sync_filtered_selection();
                }
                Screen::Mods => {
                    self.mods_filter.insert_str(text);
                    self.sync_filtered_selection();
                }
                Screen::Logs => {
                    self.log_filter.insert_str(text);
                    self.log_offset = 0;
                    self.log_follow = true;
                }
                _ => {}
            }
            return;
        }

        // Global terminal drag-and-drop: dragging file(s) from a file manager
        // onto the terminal arrives via bracketed paste. Detect existing paths
        // and open the smart Drop Import preview modal.
        let parsed = crate::asset_import::parse_dropped_paths(text);
        let existing: Vec<std::path::PathBuf> = parsed.into_iter().filter(|p| p.exists()).collect();
        if !existing.is_empty() {
            self.open_drop_import(existing);
        }
    }

    pub fn open_drop_import(&mut self, paths: Vec<std::path::PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let assets: Vec<crate::asset_import::DetectedAsset> = paths
            .iter()
            .map(|p| crate::asset_import::inspect_asset(p))
            .collect();
        let has_loader_modpack = assets.iter().any(|a| {
            matches!(
                &a.kind,
                crate::asset_import::AssetKind::Modpack(s) if s.loader.is_some()
            )
        });
        let target_instance = self.settings.active_version.clone().or_else(|| {
            if self.versions.len() == 1 {
                Some(self.versions[0].id.clone())
            } else {
                None
            }
        });
        self.search.open = false;
        self.modal = Some(Modal::DropImport(DropImportState {
            assets,
            selected: 0,
            target_instance,
            install_loader: has_loader_modpack,
            enable_packs: true,
        }));
    }

    pub fn open_command_palette(&mut self) {
        self.search.open = false;
        self.modal = Some(Modal::CommandPalette(CommandPaletteState::new(self.lang())));
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> AppCommand {
        self.note_activity();
        if key.kind == KeyEventKind::Release {
            return AppCommand::None;
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            if matches!(
                self.modal,
                Some(
                    Modal::ClientSetup { .. }
                        | Modal::Login { .. }
                        | Modal::Input {
                            action: InputAction::MicrosoftClient,
                            ..
                        }
                        | Modal::Confirm {
                            action: ConfirmAction::ChangeClient(_),
                            ..
                        }
                )
            ) {
                self.modal = None;
                return AppCommand::None;
            }
            self.request_quit();
            return AppCommand::None;
        }
        if self.splash_active() {
            self.skip_splash();
            return AppCommand::None;
        }
        if self.modal.is_some() {
            return self.handle_modal_key(key);
        }
        if key.code == KeyCode::Char('p') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.open_command_palette();
            return AppCommand::None;
        }
        if self.search.open {
            return self.handle_search_key(key);
        }
        if self.inline_filter_active() {
            self.handle_inline_filter_key(key);
            return AppCommand::None;
        }
        if key.code == KeyCode::Char(':') {
            self.open_command_palette();
            return AppCommand::None;
        }
        if key.code == KeyCode::Esc && self.job.as_ref().is_some_and(|job| job.finished.is_some()) {
            self.job = None;
            return AppCommand::None;
        }
        if key.code == KeyCode::Char('c') && self.job.as_ref().is_some_and(JobView::is_running) {
            self.cancel_job();
            return AppCommand::None;
        }
        if key.code == KeyCode::F(5) {
            if let Some(version) = self
                .job
                .as_ref()
                .and_then(JobView::retry_target)
                .map(str::to_owned)
            {
                self.begin_download(version);
            } else {
                self.toast(
                    LogLevel::Info,
                    self.lang().pick(
                        "F5 retries failed version downloads only",
                        "F5 仅用于重试失败的版本下载",
                    ),
                );
            }
            return AppCommand::None;
        }
        if key.code == KeyCode::Char('C')
            && matches!(
                self.screen,
                Screen::Dashboard | Screen::Mods | Screen::Content
            )
        {
            return self.open_curseforge();
        }
        if key.code == KeyCode::F(6) {
            self.open_installed_version_picker();
            return AppCommand::None;
        }
        if matches!(
            self.screen,
            Screen::Dashboard
                | Screen::Mods
                | Screen::Content
                | Screen::Settings
                | Screen::Versions
        ) {
            match key.code {
                KeyCode::F(7) | KeyCode::Char('K') => {
                    self.open_instance_config_picker();
                    return AppCommand::None;
                }
                KeyCode::F(8) => {
                    self.open_game_options_picker();
                    return AppCommand::None;
                }
                _ => {}
            }
        }
        match key.code {
            KeyCode::Char('q') => {
                self.request_quit();
                AppCommand::None
            }
            KeyCode::Char('?') | KeyCode::F(1) => {
                self.modal = Some(Modal::Help { scroll: 0 });
                AppCommand::None
            }
            KeyCode::Char('j') => {
                if self.job.is_some() {
                    self.show_job_panel = !self.show_job_panel;
                } else {
                    self.toast(
                        LogLevel::Info,
                        self.lang().pick(
                            "No task · n on Home to download",
                            "暂无任务 · 在概览按 n 下载",
                        ),
                    );
                }
                AppCommand::None
            }
            KeyCode::Char('l') => {
                self.screen = Screen::Logs;
                AppCommand::None
            }
            KeyCode::Tab => {
                self.screen = self.screen.next();
                AppCommand::None
            }
            KeyCode::BackTab => {
                self.screen = self.screen.previous();
                AppCommand::None
            }
            KeyCode::Char('1') => {
                self.screen = Screen::Dashboard;
                AppCommand::None
            }
            KeyCode::Char('2') => {
                self.screen = Screen::Versions;
                AppCommand::None
            }
            KeyCode::Char('3') => {
                self.screen = Screen::Mods;
                AppCommand::None
            }
            KeyCode::Char('4') => {
                self.screen = Screen::Content;
                AppCommand::None
            }
            KeyCode::Char('5') => {
                self.screen = Screen::Accounts;
                AppCommand::None
            }
            KeyCode::Char('6') => {
                self.screen = Screen::Settings;
                AppCommand::None
            }
            KeyCode::Char('7') => {
                self.screen = Screen::Logs;
                AppCommand::None
            }
            KeyCode::Char('8') => {
                self.screen = Screen::About;
                AppCommand::None
            }
            KeyCode::Char('9') => {
                self.screen = Screen::Tools;
                AppCommand::None
            }
            KeyCode::Esc => {
                if self.screen == Screen::Versions && !self.versions_filter.value().is_empty() {
                    self.versions_filter.clear();
                    self.sync_filtered_selection();
                    AppCommand::None
                } else if self.screen == Screen::Mods && !self.mods_filter.value().is_empty() {
                    self.mods_filter.clear();
                    self.sync_filtered_selection();
                    AppCommand::None
                } else if self.screen == Screen::Logs
                    && (!self.log_filter.value().is_empty() || self.log_min_level != 0)
                {
                    self.log_filter.clear();
                    self.log_min_level = 0;
                    self.log_offset = 0;
                    self.log_follow = true;
                    AppCommand::None
                } else if self.screen != Screen::Dashboard {
                    self.screen = Screen::Dashboard;
                    AppCommand::None
                } else {
                    AppCommand::None
                }
            }
            _ => match self.screen {
                Screen::Dashboard => self.handle_dashboard_key(key),
                Screen::Versions => self.handle_versions_key(key),
                Screen::Mods => self.handle_mods_key(key),
                Screen::Content => self.handle_content_key(key),
                Screen::Accounts => self.handle_accounts_key(key),
                Screen::Settings => self.handle_settings_key(key),
                Screen::Logs => self.handle_logs_key(key),
                Screen::About => self.handle_about_key(key),
                Screen::Tools => self.handle_tools_key(key),
            },
        }
    }

    pub fn handle_mouse(&mut self, event: MouseEvent, hit: Option<MouseAction>) -> AppCommand {
        self.note_activity();
        if self.splash_active() {
            if matches!(event.kind, MouseEventKind::Down(MouseButton::Left)) {
                self.skip_splash();
            }
            return AppCommand::None;
        }
        match event.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let Some(action) = hit else {
                    self.last_click = None;
                    return AppCommand::None;
                };
                let now = Instant::now();
                let double_click = self.last_click.is_some_and(|(last, at)| {
                    last == action && now.duration_since(at) < Duration::from_millis(450)
                });
                self.last_click = Some((action, now));
                self.apply_mouse_action(action, double_click)
            }
            MouseEventKind::ScrollUp => {
                self.last_click = None;
                self.scroll_mouse(true);
                AppCommand::None
            }
            MouseEventKind::ScrollDown => {
                self.last_click = None;
                self.scroll_mouse(false);
                AppCommand::None
            }
            _ => AppCommand::None,
        }
    }

    fn apply_mouse_action(&mut self, action: MouseAction, double_click: bool) -> AppCommand {
        match action {
            MouseAction::Noop => {}
            MouseAction::PickInstance => self.open_installed_version_picker(),
            MouseAction::InstanceConfigShortcut => self.open_instance_config_picker(),
            MouseAction::GameOptionsShortcut => self.open_game_options_picker(),
            MouseAction::Nav(screen) => {
                self.screen = screen;
                self.search.open = false;
            }
            MouseAction::OpenPalette => self.open_command_palette(),
            MouseAction::PaletteRow(index) => {
                let lang = self.lang();
                let mut chosen: Option<&'static str> = None;
                if let Some(Modal::CommandPalette(palette)) = self.modal.as_mut() {
                    if index >= palette.filtered.len() {
                        return AppCommand::None;
                    }
                    if double_click && palette.selected == index {
                        chosen = palette.selected_command(lang).map(|item| item.id);
                    } else {
                        palette.selected = index;
                        palette.list_state.select(Some(index));
                    }
                }
                if let Some(cmd_id) = chosen {
                    self.modal = None;
                    return self.execute_palette_command(cmd_id);
                }
            }
            MouseAction::ActivateInstance(idx) => {
                if let Some(row) = self.versions.get(idx) {
                    self.set_active_version(row.id.clone());
                }
            }
            MouseAction::DashboardPrimary => return self.play_active(),
            MouseAction::DashboardActivity => self.screen = Screen::Logs,
            MouseAction::QuickAction(quick) => match quick {
                QuickAction::CurseForge => return self.open_curseforge(),
                QuickAction::Download => self.open_remote_picker(),
                QuickAction::Loader => self.open_loader_picker(),
                QuickAction::SearchMods => self.open_search(),
                QuickAction::Accounts => self.screen = Screen::Accounts,
                QuickAction::Speedtest => {
                    self.screen = Screen::Tools;
                    self.tools_cursor = 1;
                    self.begin_speedtest();
                }
                QuickAction::Doctor => {
                    self.screen = Screen::Tools;
                    self.tools_cursor = 0;
                    self.begin_doctor();
                }
                QuickAction::Settings => self.screen = Screen::Settings,
            },
            MouseAction::StatVersions => self.screen = Screen::Versions,
            MouseAction::StatMods => self.screen = Screen::Mods,
            MouseAction::StatSettings => self.screen = Screen::Settings,
            MouseAction::SettingsRow(index) => {
                self.settings_cursor = index.min(SETTINGS_ROWS - 1);
            }
            MouseAction::SettingsDecrease(index) => {
                self.settings_cursor = index.min(SETTINGS_ROWS - 1);
                if matches!(index, 0 | 6 | 7 | 9 | 10 | 13 | 15) {
                    self.settings_activate();
                } else {
                    self.settings_adjust(-1);
                }
            }
            MouseAction::SettingsIncrease(index) => {
                self.settings_cursor = index.min(SETTINGS_ROWS - 1);
                if matches!(index, 0 | 6 | 7 | 9 | 10 | 13 | 15) {
                    self.settings_activate();
                } else {
                    self.settings_adjust(1);
                }
            }
            MouseAction::VersionsRow(visible_index) => {
                let visible = self.filtered_version_indices();
                let Some(&index) = visible.get(visible_index) else {
                    return AppCommand::None;
                };
                if double_click && self.version_sel == index {
                    let version = self.versions[index].id.clone();
                    return self.launch_version(version);
                }
                self.version_sel = index;
                self.version_state.select(Some(visible_index));
            }
            MouseAction::ModsRow(visible_index) => {
                let visible = self.filtered_mod_indices();
                let Some(&index) = visible.get(visible_index) else {
                    return AppCommand::None;
                };
                if double_click && self.mod_sel == index {
                    self.toggle_selected_mod();
                } else {
                    self.mod_sel = index;
                    self.mod_state.select(Some(visible_index));
                }
            }
            MouseAction::ContentTab(index) => {
                if let Some(kind) = ContentKind::ALL.get(index) {
                    self.content_kind = *kind;
                }
            }
            MouseAction::ContentRow(index) => match self.content_kind {
                ContentKind::Saves => {
                    if index >= self.saves.len() {
                        return AppCommand::None;
                    }
                    if double_click && self.save_sel == index {
                        let folder = self.saves[index].folder.clone();
                        self.begin_backup_save(folder);
                    } else {
                        self.save_sel = index;
                        self.save_state.select(Some(index));
                    }
                }
                ContentKind::ResourcePacks => {
                    if index >= self.resourcepacks.len() {
                        return AppCommand::None;
                    }
                    if double_click && self.pack_sel == index {
                        self.toggle_selected_resourcepack();
                    } else {
                        self.pack_sel = index;
                        self.pack_state.select(Some(index));
                    }
                }
                ContentKind::Shaders => {
                    if index >= self.shaders.len() {
                        return AppCommand::None;
                    }
                    if double_click && self.shader_sel == index {
                        self.toggle_selected_shader();
                    } else {
                        self.shader_sel = index;
                        self.shader_state.select(Some(index));
                    }
                }
            },
            MouseAction::AccountsRow(index) => {
                if index >= self.accounts.len() {
                    return AppCommand::None;
                }
                if double_click && self.account_sel == index {
                    self.set_selected_default();
                } else {
                    self.account_sel = index;
                    self.account_state.select(Some(index));
                }
            }
            MouseAction::ToolsRow(index) => {
                let idx = index.min(TOOLS_COUNT - 1);
                if double_click && self.tools_cursor == idx {
                    self.run_selected_tool();
                } else {
                    self.tools_cursor = idx;
                }
            }
            MouseAction::ToolsRun => self.run_selected_tool(),
            MouseAction::ToolsApplyMirror => self.apply_speedtest_recommended(),
            MouseAction::ToolsApplyPrune => self.confirm_apply_prune(),
            MouseAction::ToolsPingInput => self.open_ping_server_input(),
            MouseAction::ToolsAddServer => self.open_add_server_input(),
            MouseAction::ToolsSetServer => self.set_selected_server_as_autojoin(),
            MouseAction::ToolsToggleLogErrors => {
                self.game_log_errors_only = !self.game_log_errors_only;
                self.begin_game_log();
            }
            MouseAction::ToolsServerRow(index) => {
                if index < self.server_pings.len() {
                    if double_click && self.server_sel == index {
                        self.set_selected_server_as_autojoin();
                    } else {
                        self.server_sel = index;
                    }
                }
            }
            MouseAction::SearchInput => {
                self.search.focus = SearchFocus::Input;
            }
            MouseAction::SearchRow(index) => {
                if index >= self.search.results.len() {
                    return AppCommand::None;
                }
                self.search.selected = index;
                self.search.list_state.select(Some(index));
                self.search.focus = SearchFocus::Results;
                if double_click {
                    self.open_selected_search_detail();
                }
            }
            MouseAction::SearchKindTab(index) => {
                if let Some(&kind) = DiscoverKind::ALL.get(index) {
                    self.switch_discover_kind(kind);
                }
            }
            MouseAction::DetailBack => self.close_or_pop_detail(),
            MouseAction::DetailVersionRow(index) => {
                let count = self.search.detail.filtered_indices().len();
                if index >= count {
                    return AppCommand::None;
                }
                if double_click && self.search.detail.selected == index {
                    self.confirm_detail_version_install(false);
                } else {
                    self.search.detail.selected = index;
                    self.search.detail.list_state.select(Some(index));
                    self.search.detail.dep_cursor = 0;
                }
            }
            MouseAction::DetailFilterMc => self.search.detail.cycle_mc_filter(),
            MouseAction::DetailFilterLoader => self.search.detail.cycle_loader_filter(),
            MouseAction::DetailFilterChannel => self.search.detail.cycle_channel(),
            MouseAction::DetailFilterSort => self.search.detail.cycle_sort(),
            MouseAction::DetailFilterCompat => self.search.detail.toggle_compatible_only(),
            MouseAction::DetailInstallSelected => self.confirm_detail_version_install(false),
            MouseAction::DetailInstallRecommended => self.confirm_detail_version_install(true),
            MouseAction::DetailInspectDep(dep_idx) => {
                let target = self
                    .search
                    .detail
                    .inspectable_deps()
                    .get(dep_idx)
                    .map(|d| {
                        (
                            d.slug
                                .clone()
                                .or_else(|| d.project_id.clone())
                                .unwrap_or_default(),
                            d.title.clone(),
                        )
                    })
                    .filter(|(s, _)| !s.is_empty());
                if let Some((slug, title)) = target {
                    self.drill_into_dependency(slug, title);
                }
            }
            MouseAction::PickerRow(index) => {
                let mut chosen = None;
                if let Some(Modal::Picker(picker)) = self.modal.as_mut() {
                    if index >= picker.filtered.len() {
                        return AppCommand::None;
                    }
                    if double_click && picker.selected == index {
                        if let Some(item) = picker.selected_item() {
                            chosen = Some((picker.kind, item.id.clone()));
                        }
                    } else {
                        picker.selected = index;
                        picker.list_state.select(Some(index));
                    }
                }
                if let Some((kind, id)) = chosen {
                    self.modal = None;
                    return self.apply_pick(kind, &id);
                }
            }
            MouseAction::AccountKey(key) => {
                return self
                    .handle_accounts_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::empty()))
            }
            MouseAction::ClientKey(key) => {
                return self.handle_modal_key(KeyEvent::new(key, KeyModifiers::empty()))
            }
            MouseAction::LoginRow(index) => {
                let mut chosen = None;
                if let Some(Modal::Login { selected }) = self.modal.as_mut() {
                    if double_click && *selected == index {
                        chosen = Some(if index == 0 {
                            LoginMode::Browser
                        } else {
                            LoginMode::ManualBrowser
                        });
                    } else {
                        *selected = index.min(1);
                    }
                }
                if let Some(mode) = chosen {
                    self.modal = None;
                    return self.request_login(mode);
                }
            }
            MouseAction::ConfirmYes => {
                if let Some(Modal::Confirm { action, .. }) = self.modal.take() {
                    return self.apply_confirm(action);
                }
            }
            MouseAction::ConfirmNo | MouseAction::CloseModal => {
                self.modal = None;
            }
            MouseAction::DropImportRow(index) => {
                if let Some(Modal::DropImport(state)) = self.modal.as_mut() {
                    if index < state.assets.len() {
                        state.selected = index;
                    }
                }
            }
            MouseAction::DropImportToggleLoader => {
                if let Some(Modal::DropImport(state)) = self.modal.as_mut() {
                    state.install_loader = !state.install_loader;
                }
            }
            MouseAction::DropImportToggleEnable => {
                if let Some(Modal::DropImport(state)) = self.modal.as_mut() {
                    state.enable_packs = !state.enable_packs;
                }
            }
            MouseAction::DropImportConfirm => {
                if let Some(Modal::DropImport(state)) = self.modal.take() {
                    self.confirm_drop_import(state);
                }
            }
            MouseAction::JobCancel => self.cancel_job(),
        }
        AppCommand::None
    }

    fn scroll_mouse(&mut self, up: bool) {
        if let Some(modal) = self.modal.as_mut() {
            match modal {
                Modal::Help { scroll } | Modal::ClientSetup { scroll, .. } => {
                    if up {
                        *scroll = scroll.saturating_sub(3);
                    } else {
                        *scroll = scroll.saturating_add(3);
                    }
                }
                Modal::Picker(picker) => picker.move_selection(if up { -1 } else { 1 }),
                Modal::Login { selected } => {
                    if up {
                        *selected = selected.saturating_sub(1);
                    } else {
                        *selected = (*selected + 1).min(1);
                    }
                }
                Modal::CommandPalette(palette) => palette.move_selection(if up { -1 } else { 1 }),
                Modal::DropImport(state) => {
                    if !state.assets.is_empty() {
                        if up {
                            state.selected = state.selected.saturating_sub(1);
                        } else {
                            state.selected = (state.selected + 1).min(state.assets.len() - 1);
                        }
                    }
                }
                Modal::Confirm { .. } | Modal::Input { .. } => {}
            }
            return;
        }
        if self.search.open {
            if self.search.detail.open {
                self.search.detail.move_selection(if up { -1 } else { 1 });
                return;
            }
            if !self.search.results.is_empty() {
                self.search.focus = SearchFocus::Results;
                if up {
                    self.search.selected = self.search.selected.saturating_sub(1);
                } else {
                    self.search.selected =
                        (self.search.selected + 1).min(self.search.results.len() - 1);
                }
                self.search.list_state.select(Some(self.search.selected));
            }
            return;
        }
        match self.screen {
            Screen::Dashboard => {}
            Screen::Versions => self.move_filtered_version(if up { -1 } else { 1 }),
            Screen::Mods => self.move_filtered_mod(if up { -1 } else { 1 }),
            Screen::Content => self.move_content_selection(if up { -1 } else { 1 }),
            Screen::Accounts => {
                if !self.accounts.is_empty() {
                    self.account_sel = if up {
                        self.account_sel.saturating_sub(1)
                    } else {
                        (self.account_sel + 1).min(self.accounts.len() - 1)
                    };
                    self.account_state.select(Some(self.account_sel));
                }
            }
            Screen::Settings => {
                self.settings_cursor = if up {
                    self.settings_cursor.saturating_sub(1)
                } else {
                    (self.settings_cursor + 1).min(SETTINGS_ROWS - 1)
                };
            }
            Screen::Logs => {
                let count = self.filtered_log_indices().len();
                if up {
                    self.log_follow = false;
                    self.log_offset = (self.log_offset + 1).min(count.saturating_sub(1));
                } else {
                    self.log_offset = self.log_offset.saturating_sub(1);
                    if self.log_offset == 0 {
                        self.log_follow = true;
                    }
                }
            }
            Screen::About => {}
            Screen::Tools => {
                if self.tools_cursor == 9 && self.game_log.is_some() {
                    let max_scroll = self
                        .game_log
                        .as_ref()
                        .map(|s| s.lines.len().saturating_sub(1))
                        .unwrap_or(0);
                    if up {
                        self.game_log_scroll = self.game_log_scroll.saturating_sub(3);
                    } else {
                        self.game_log_scroll = (self.game_log_scroll + 3).min(max_scroll);
                    }
                } else {
                    self.tools_cursor = if up {
                        self.tools_cursor.saturating_sub(1)
                    } else {
                        (self.tools_cursor + 1).min(TOOLS_COUNT - 1)
                    };
                }
            }
        }
    }

    fn open_curseforge(&mut self) -> AppCommand {
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return AppCommand::None;
        }
        AppCommand::Suspend(SuspendTask::CurseForge)
    }
    fn handle_dashboard_key(&mut self, key: KeyEvent) -> AppCommand {
        match key.code {
            KeyCode::Up | KeyCode::Down if self.versions.len() > 1 => {
                let pos = self
                    .versions
                    .iter()
                    .position(|v| Some(&v.id) == self.settings.active_version.as_ref())
                    .unwrap_or_default();
                let n = self.versions.len();
                let next = if key.code == KeyCode::Up {
                    (pos + n - 1) % n
                } else {
                    (pos + 1) % n
                };
                self.set_active_version(self.versions[next].id.clone());
                AppCommand::None
            }
            KeyCode::Enter | KeyCode::Char('p') => self.play_active(),
            KeyCode::Char('u') => {
                // The dashboard update badge opens the known results. Checking
                // for fresh metadata is still a separate action on the Mods page.
                self.screen = Screen::Mods;
                if self.mod_updates.is_empty() {
                    self.toast(
                        LogLevel::Info,
                        self.lang()
                            .pick("Press u to check for updates", "按 u 检查模组更新"),
                    );
                }
                AppCommand::None
            }
            KeyCode::Char('n') => {
                self.open_remote_picker();
                AppCommand::None
            }
            KeyCode::Char('i') => {
                self.open_loader_picker();
                AppCommand::None
            }
            KeyCode::Char('s') => {
                self.open_search();
                AppCommand::None
            }
            KeyCode::Char('a') => {
                self.screen = Screen::Accounts;
                AppCommand::None
            }
            KeyCode::Char('t') => {
                self.screen = Screen::Tools;
                self.tools_cursor = 1;
                self.begin_speedtest();
                AppCommand::None
            }
            KeyCode::Char('d') => {
                self.screen = Screen::Tools;
                self.tools_cursor = 0;
                self.begin_doctor();
                AppCommand::None
            }
            KeyCode::Char('P') => {
                self.screen = Screen::Tools;
                self.tools_cursor = 8;
                self.begin_server_pings();
                AppCommand::None
            }
            KeyCode::Char('L') => {
                self.screen = Screen::Tools;
                self.tools_cursor = 9;
                self.begin_game_log();
                AppCommand::None
            }
            KeyCode::Char('U') => {
                self.screen = Screen::Tools;
                self.tools_cursor = 10;
                self.begin_disk_stats();
                AppCommand::None
            }
            KeyCode::Char('r') => {
                self.refresh_local();
                self.log_and_toast(
                    LogLevel::Info,
                    self.lang().pick("Workspace refreshed", "工作区已刷新"),
                );
                AppCommand::None
            }
            _ => AppCommand::None,
        }
    }

    fn handle_versions_key(&mut self, key: KeyEvent) -> AppCommand {
        match key.code {
            KeyCode::Up => {
                self.move_filtered_version(-1);
                AppCommand::None
            }
            KeyCode::Down => {
                self.move_filtered_version(1);
                AppCommand::None
            }
            KeyCode::PageUp => {
                self.move_filtered_version(-8);
                AppCommand::None
            }
            KeyCode::PageDown => {
                self.move_filtered_version(8);
                AppCommand::None
            }
            KeyCode::Home => {
                self.move_filtered_version(isize::MIN / 2);
                AppCommand::None
            }
            KeyCode::End => {
                self.move_filtered_version(isize::MAX / 2);
                AppCommand::None
            }
            KeyCode::Char('f') => {
                self.versions_filtering = true;
                AppCommand::None
            }
            KeyCode::Enter | KeyCode::Char('p') => {
                if let Some(version) = self.selected_version().map(|row| row.id.clone()) {
                    self.launch_version(version)
                } else {
                    self.toast(
                        LogLevel::Warn,
                        self.lang().pick("No version selected", "未选择版本"),
                    );
                    AppCommand::None
                }
            }
            KeyCode::Char('v') => {
                if let Some(version) = self.selected_version().map(|row| row.id.clone()) {
                    self.set_active_version(version);
                }
                AppCommand::None
            }
            KeyCode::Char('o') => {
                self.open_game_options_picker();
                AppCommand::None
            }
            KeyCode::Char('L') => {
                if let Some(version) = self.selected_version().map(|row| row.id.clone()) {
                    self.screen = Screen::Tools;
                    self.tools_cursor = 9;
                    self.begin_game_log_for(version);
                }
                AppCommand::None
            }
            KeyCode::Char('n') => {
                self.open_remote_picker();
                AppCommand::None
            }
            KeyCode::Char('i' | 'm' | 'w' | 's') => {
                if let Some(version) = self.selected_version().map(|v| v.id.clone()) {
                    if self.settings.active_version.as_ref() != Some(&version) {
                        self.set_active_version(version.clone());
                        if self.settings.active_version.as_ref() != Some(&version) {
                            return AppCommand::None;
                        }
                    }
                    match key.code {
                        KeyCode::Char('m') => self.screen = Screen::Mods,
                        KeyCode::Char('w') => self.screen = Screen::Content,
                        KeyCode::Char('s') => self.open_search(),
                        _ => self.open_loader_picker(),
                    }
                }
                AppCommand::None
            }
            KeyCode::Char('r') => {
                self.refresh_local();
                self.log_and_toast(
                    LogLevel::Info,
                    self.lang().pick("Version list refreshed", "版本列表已刷新"),
                );
                AppCommand::None
            }
            KeyCode::Char('d') => {
                if let Some(version) = self.selected_version().map(|row| row.id.clone()) {
                    let lang = self.lang();
                    self.modal = Some(Modal::Confirm {
                        title: if lang == Lang::Chinese {
                            format!("删除实例 {version}")
                        } else {
                            format!("Delete instance {version}")
                        },
                        lines: vec![
                            lang.pick(
                                "The instance directory, saves and mods are deleted.",
                                "实例目录、存档和模组都会被删除。",
                            )
                            .into(),
                            lang.pick(
                                "Keep saves with the CLI: remove-version -v <id> --keep-saves --yes",
                                "如需保留存档：remove-version -v <id> --keep-saves --yes",
                            )
                            .into(),
                        ],
                        action: ConfirmAction::RemoveVersion(version),
                        danger: true,
                    });
                }
                AppCommand::None
            }
            KeyCode::Char('R') => {
                self.open_rename_input();
                AppCommand::None
            }
            KeyCode::Char('c') => {
                self.open_copy_input();
                AppCommand::None
            }
            KeyCode::Char('e') => {
                self.open_export_input();
                AppCommand::None
            }
            KeyCode::Char('I') => {
                self.open_import_modpack_input();
                AppCommand::None
            }
            KeyCode::Char('B') => {
                self.confirm_backup_instance();
                AppCommand::None
            }

            _ => AppCommand::None,
        }
    }

    fn handle_mods_key(&mut self, key: KeyEvent) -> AppCommand {
        match key.code {
            KeyCode::Up => {
                self.move_filtered_mod(-1);
                AppCommand::None
            }
            KeyCode::Down => {
                self.move_filtered_mod(1);
                AppCommand::None
            }
            KeyCode::PageUp => {
                self.move_filtered_mod(-8);
                AppCommand::None
            }
            KeyCode::PageDown => {
                self.move_filtered_mod(8);
                AppCommand::None
            }
            KeyCode::Home => {
                self.move_filtered_mod(isize::MIN / 2);
                AppCommand::None
            }
            KeyCode::End => {
                self.move_filtered_mod(isize::MAX / 2);
                AppCommand::None
            }
            KeyCode::Char('f') => {
                self.mods_filtering = true;
                AppCommand::None
            }
            KeyCode::Char('E') => {
                self.confirm_set_all_mods(true);
                AppCommand::None
            }
            KeyCode::Char('D') => {
                self.confirm_set_all_mods(false);
                AppCommand::None
            }
            KeyCode::Char(' ') => {
                self.toggle_selected_mod();
                AppCommand::None
            }
            KeyCode::Char('x') => {
                if let Some(mod_row) = self.selected_mod() {
                    let file = mod_row.file.clone();
                    let display = mod_row.display.clone();
                    let lang = self.lang();
                    self.modal = Some(Modal::Confirm {
                        title: lang.pick("Uninstall mod", "卸载模组").into(),
                        lines: vec![
                            if lang == Lang::Chinese {
                                format!("从当前版本移除 {display}？")
                            } else {
                                format!("Remove {display} from the active version?")
                            },
                            lang.pick(
                                "The jar file is deleted from disk.",
                                "JAR 文件将从磁盘删除。",
                            )
                            .into(),
                        ],
                        action: ConfirmAction::UninstallMod(file),
                        danger: true,
                    });
                }
                AppCommand::None
            }
            KeyCode::Char('s') | KeyCode::Char('/') => {
                self.open_search();
                AppCommand::None
            }
            KeyCode::Char('v') => {
                self.open_installed_version_picker();
                AppCommand::None
            }
            KeyCode::Char('r') => {
                self.refresh_mods();
                self.log_and_toast(
                    LogLevel::Info,
                    self.lang().pick("Mod list refreshed", "模组列表已刷新"),
                );
                AppCommand::None
            }
            KeyCode::Char('u') => {
                self.begin_update_check();
                AppCommand::None
            }
            KeyCode::Char('U') => {
                self.confirm_apply_updates();
                AppCommand::None
            }
            KeyCode::Char('O') => {
                self.confirm_optimize_mods();
                AppCommand::None
            }
            _ => AppCommand::None,
        }
    }

    fn handle_content_key(&mut self, key: KeyEvent) -> AppCommand {
        match key.code {
            KeyCode::Up => self.move_content_selection(-1),
            KeyCode::Down => self.move_content_selection(1),
            KeyCode::PageUp => self.move_content_selection(-8),
            KeyCode::PageDown => self.move_content_selection(8),
            KeyCode::Char('t') | KeyCode::Char(']') => {
                self.content_kind = self.content_kind.next();
            }
            KeyCode::Char('[') => {
                self.content_kind = self.content_kind.previous();
            }
            KeyCode::Char(' ') | KeyCode::Enter => match self.content_kind {
                ContentKind::Saves => self.backup_selected_save(),
                ContentKind::ResourcePacks => self.toggle_selected_resourcepack(),
                ContentKind::Shaders => self.toggle_selected_shader(),
            },
            KeyCode::Char('d') => match self.content_kind {
                ContentKind::Saves => {}
                ContentKind::ResourcePacks => {
                    self.open_discover(DiscoverKind::ResourcePacks);
                }
                ContentKind::Shaders => {
                    self.open_discover(DiscoverKind::Shaders);
                }
            },
            KeyCode::Char('b') => {
                if self.content_kind == ContentKind::Saves {
                    self.backup_selected_save();
                }
            }
            KeyCode::Char('i') => self.open_content_import(),
            KeyCode::Char('x') => self.confirm_delete_content(),
            KeyCode::Char('o') => self.open_content_dir(),
            KeyCode::Char('v') => self.open_installed_version_picker(),
            KeyCode::Char('r') => {
                self.refresh_content();
                self.log_and_toast(
                    LogLevel::Info,
                    self.lang().pick("Content list refreshed", "内容列表已刷新"),
                );
            }
            _ => {}
        }
        AppCommand::None
    }

    fn move_content_selection(&mut self, delta: isize) {
        match self.content_kind {
            ContentKind::Saves => {
                if !self.saves.is_empty() {
                    self.save_sel = (self.save_sel as isize + delta)
                        .clamp(0, self.saves.len() as isize - 1)
                        as usize;
                    self.save_state.select(Some(self.save_sel));
                }
            }
            ContentKind::ResourcePacks => {
                if !self.resourcepacks.is_empty() {
                    self.pack_sel = (self.pack_sel as isize + delta)
                        .clamp(0, self.resourcepacks.len() as isize - 1)
                        as usize;
                    self.pack_state.select(Some(self.pack_sel));
                }
            }
            ContentKind::Shaders => {
                if !self.shaders.is_empty() {
                    self.shader_sel = (self.shader_sel as isize + delta)
                        .clamp(0, self.shaders.len() as isize - 1)
                        as usize;
                    self.shader_state.select(Some(self.shader_sel));
                }
            }
        }
    }

    fn backup_selected_save(&mut self) {
        let Some(save) = self.selected_save() else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick("No world selected", "未选择存档"),
            );
            return;
        };
        let folder = save.folder.clone();
        self.begin_backup_save(folder);
    }

    fn toggle_selected_resourcepack(&mut self) {
        let lang = self.lang();
        let Some(pack) = self.selected_resourcepack() else {
            self.toast(
                LogLevel::Warn,
                lang.pick("No resource pack selected", "未选择资源包"),
            );
            return;
        };
        let file = pack.file.clone();
        let enabled = !pack.enabled;
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        };
        let manager = crate::content::ContentManager::new(&self.game_dir);
        match manager.set_resourcepack_enabled(&version, &file, enabled) {
            Ok(_) => {
                self.refresh_content();
                if let Some(index) = self.resourcepacks.iter().position(|pack| pack.file == file) {
                    self.pack_sel = index;
                    self.pack_state.select(Some(index));
                }
                let message = if lang == Lang::Chinese {
                    format!("{}资源包 {file}", if enabled { "已启用" } else { "已禁用" })
                } else {
                    format!(
                        "{} resource pack {file}",
                        if enabled { "Enabled" } else { "Disabled" }
                    )
                };
                self.log_and_toast(LogLevel::Ok, message);
            }
            Err(error) => self.log_and_toast(LogLevel::Error, error.to_string()),
        }
    }

    fn toggle_selected_shader(&mut self) {
        let lang = self.lang();
        let Some(shader) = self.selected_shader() else {
            self.toast(
                LogLevel::Warn,
                lang.pick("No shader pack selected", "未选择光影包"),
            );
            return;
        };
        let file = shader.file.clone();
        let enabled = !shader.enabled;
        let Some(version) = self.settings.active_version.clone() else {
            return;
        };
        let manager = crate::content::ContentManager::new(&self.game_dir);
        let result = if enabled {
            manager
                .set_shader_enabled(&version, &file, true)
                .map(|_| ())
        } else {
            manager.disable_shader(&version)
        };
        match result {
            Ok(()) => {
                self.refresh_content();
                if let Some(index) = self.shaders.iter().position(|shader| shader.file == file) {
                    self.shader_sel = index;
                    self.shader_state.select(Some(index));
                }
                let message = if lang == Lang::Chinese {
                    format!("{}光影包 {file}", if enabled { "已启用" } else { "已禁用" })
                } else {
                    format!(
                        "{} shader pack {file}",
                        if enabled { "Enabled" } else { "Disabled" }
                    )
                };
                self.log_and_toast(LogLevel::Ok, message);
            }
            Err(error) => self.log_and_toast(LogLevel::Error, error.to_string()),
        }
    }

    fn open_content_import(&mut self) {
        let lang = self.lang();
        let (title, hint, action) = match self.content_kind {
            ContentKind::Saves => (
                lang.pick("Import world", "导入存档").to_string(),
                lang.pick(
                    "Path to a world .zip (launcher backup or vanilla world)",
                    "存档 .zip 的路径（启动器备份或原版世界压缩包）",
                )
                .to_string(),
                InputAction::ImportSave,
            ),
            ContentKind::ResourcePacks => (
                lang.pick("Import resource pack", "导入资源包").to_string(),
                lang.pick(
                    "Path to a pack .zip or folder",
                    "资源包 .zip 或文件夹的路径",
                )
                .to_string(),
                InputAction::ImportResourcePack,
            ),
            ContentKind::Shaders => (
                lang.pick("Import shader pack", "导入光影包").to_string(),
                lang.pick(
                    "Path to a shader .zip or folder with a shaders directory",
                    "光影包 .zip 或包含 shaders 目录的文件夹路径",
                )
                .to_string(),
                InputAction::ImportShader,
            ),
        };
        self.modal = Some(Modal::Input {
            title,
            hint,
            input: TextInput::new("").with_max_chars(1024),
            action,
            error: None,
        });
    }

    fn confirm_delete_content(&mut self) {
        let lang = self.lang();
        match self.content_kind {
            ContentKind::Saves => {
                let Some(save) = self.selected_save() else {
                    self.toast(LogLevel::Warn, lang.pick("No world selected", "未选择存档"));
                    return;
                };
                let folder = save.folder.clone();
                let name = save.name.clone();
                self.modal = Some(Modal::Confirm {
                    title: if lang == Lang::Chinese {
                        format!("删除存档 {name}")
                    } else {
                        format!("Delete world {name}")
                    },
                    lines: vec![
                        if lang == Lang::Chinese {
                            format!("永久删除文件夹 {folder} 及其中的区域文件？")
                        } else {
                            format!("Permanently delete folder {folder} and its region files?")
                        },
                        lang.pick(
                            "Back it up first with b; this cannot be undone.",
                            "建议先按 b 备份；此操作无法撤销。",
                        )
                        .into(),
                    ],
                    action: ConfirmAction::DeleteSave(folder),
                    danger: true,
                });
            }
            ContentKind::ResourcePacks => {
                let Some(pack) = self.selected_resourcepack() else {
                    self.toast(
                        LogLevel::Warn,
                        lang.pick("No resource pack selected", "未选择资源包"),
                    );
                    return;
                };
                let file = pack.file.clone();
                self.modal = Some(Modal::Confirm {
                    title: lang.pick("Delete resource pack", "删除资源包").into(),
                    lines: vec![
                        if lang == Lang::Chinese {
                            format!("从实例中删除 {file}？")
                        } else {
                            format!("Remove {file} from this instance?")
                        },
                        lang.pick(
                            "It is also removed from options.txt.",
                            "它也会从 options.txt 中移除。",
                        )
                        .into(),
                    ],
                    action: ConfirmAction::DeleteResourcePack(file),
                    danger: true,
                });
            }
            ContentKind::Shaders => {
                let Some(shader) = self.selected_shader() else {
                    self.toast(
                        LogLevel::Warn,
                        lang.pick("No shader pack selected", "未选择光影包"),
                    );
                    return;
                };
                let file = shader.file.clone();
                self.modal = Some(Modal::Confirm {
                    title: lang.pick("Delete shader pack", "删除光影包").into(),
                    lines: vec![
                        if lang == Lang::Chinese {
                            format!("从实例中删除 {file}？")
                        } else {
                            format!("Remove {file} from this instance?")
                        },
                        lang.pick(
                            "It is disabled in options.txt as well.",
                            "同时会从 options.txt 中禁用。",
                        )
                        .into(),
                    ],
                    action: ConfirmAction::DeleteShader(file),
                    danger: true,
                });
            }
        }
    }

    fn open_content_dir(&mut self) {
        let lang = self.lang();
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        };
        let manager = crate::content::ContentManager::new(&self.game_dir);
        let dir = match self.content_kind {
            ContentKind::Saves => manager.saves_dir(&version),
            ContentKind::ResourcePacks => manager.resourcepacks_dir(&version),
            ContentKind::Shaders => manager.shaderpacks_dir(&version),
        };
        match dir {
            Ok(path) => {
                let _ = std::fs::create_dir_all(&path);
                open_path(&path);
                self.toast(LogLevel::Info, path.display().to_string());
            }
            Err(error) => self.log_and_toast(LogLevel::Error, error.to_string()),
        }
    }

    fn begin_backup_save(&mut self, folder: String) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        };
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = false;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("备份存档 {folder}")
            } else {
                format!("Backup world {folder}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_backup_save(self.tx.clone(), id, self.game_dir.clone(), version, folder);
    }

    fn begin_import_save(&mut self, archive: std::path::PathBuf) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        };
        let label = archive
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "world.zip".into());
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = false;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("导入存档 {label}")
            } else {
                format!("Import world {label}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_import_save(self.tx.clone(), id, self.game_dir.clone(), version, archive);
    }

    fn begin_import_resourcepack(&mut self, source: std::path::PathBuf) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        };
        let label = source
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "pack.zip".into());
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = false;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("导入资源包 {label}")
            } else {
                format!("Import resource pack {label}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_import_resourcepack(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            version,
            source,
        );
    }

    fn begin_import_shader(&mut self, source: std::path::PathBuf) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        };
        let label = source
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "shader.zip".into());
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = false;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("导入光影包 {label}")
            } else {
                format!("Import shader pack {label}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_import_shader(self.tx.clone(), id, self.game_dir.clone(), version, source);
    }

    fn begin_install_resourcepack(
        &mut self,
        slug: String,
        title: String,
        version_id: Option<String>,
    ) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            return;
        };
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = false;
        self.pending_shader_loader = None;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("安装资源包 {title}")
            } else {
                format!("Install resource pack {title}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_install_resourcepack(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            version,
            slug,
            title,
            version_id,
        );
    }

    fn begin_install_shader(
        &mut self,
        slug: String,
        title: String,
        version_id: Option<String>,
        support: ShaderSupport,
    ) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            return;
        };
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = false;
        self.pending_shader_loader = Some((title.clone(), support));
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("安装光影包 {title}")
            } else {
                format!("Install shader pack {title}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_install_shader(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            version,
            slug,
            title,
            version_id,
        );
    }

    fn begin_install_datapack(&mut self, slug: String, title: String, version_id: Option<String>) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            return;
        };
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = false;
        self.pending_shader_loader = None;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("安装数据包 {title}")
            } else {
                format!("Install data pack {title}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_install_datapack(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            version,
            slug,
            title,
            version_id,
        );
    }

    fn begin_install_modpack_remote(
        &mut self,
        slug: String,
        title: String,
        version_id: Option<String>,
    ) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = false;
        self.pending_shader_loader = None;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("安装整合包 {title}")
            } else {
                format!("Install modpack {title}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_install_modpack_remote(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            slug,
            title,
            version_id,
        );
    }

    fn begin_optimize_mods(&mut self) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            return;
        };
        let loader = self.active_loader_id().or_else(|| {
            InstanceManager::new(&self.game_dir)
                .loaders(&version)
                .first()
                .cloned()
        });
        let Some(loader) = loader else {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Install Fabric, NeoForge or Forge before adding optimization mods",
                    "请先安装 Fabric、NeoForge 或 Forge 再添加优化模组",
                ),
            );
            return;
        };
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = false;
        self.pending_shader_loader = None;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("安装优化模组 · {version}")
            } else {
                format!("Install optimization mods · {version}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_optimize_mods(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            self.settings.clone(),
            version,
            loader,
        );
    }

    fn prompt_shader_loader(&mut self, title: String, support: ShaderSupport) {
        let lang = self.lang();
        let Some(version) = self.settings.active_version.clone() else {
            return;
        };
        let status =
            crate::content::ContentManager::new(&self.game_dir).shader_loader_status(&version);
        let loader = self.active_loader_id().or_else(|| {
            InstanceManager::new(&self.game_dir)
                .loaders(&version)
                .first()
                .cloned()
        });
        if support.iris && !status.iris && !(support.optifine && status.optifine) {
            match loader
                .as_deref()
                .and_then(crate::discover::shader_loader_mod)
            {
                Some((mod_slug, mod_title)) => {
                    let mut lines = vec![
                        if lang == Lang::Chinese {
                            format!("{} 支持 {}", title, support.summary(true))
                        } else {
                            format!("{} supports {}.", title, support.summary(false))
                        },
                        if lang == Lang::Chinese {
                            format!("当前实例尚未安装 Iris（{}）。", version)
                        } else {
                            format!("Iris is not installed for {}.", version)
                        },
                        lang.pick(
                            "Install Iris now? Required dependencies are installed automatically.",
                            "现在安装 Iris？必需依赖会自动安装。",
                        )
                        .into(),
                    ];
                    if support.optifine && !status.optifine {
                        lines.push(
                            lang.pick(
                                "OptiFine is also supported; install it manually if you prefer it.",
                                "也支持 OptiFine；如果偏好 OptiFine 可手动安装。",
                            )
                            .into(),
                        );
                    }
                    self.modal = Some(Modal::Confirm {
                        title: lang.pick("Install shader loader", "安装光影加载器").into(),
                        lines,
                        action: ConfirmAction::InstallMod {
                            slug: mod_slug.to_string(),
                            title: mod_title.to_string(),
                            version_id: None,
                            loader_override: None,
                        },
                        danger: false,
                    });
                }
                None => self.log_and_toast(
                    LogLevel::Warn,
                    lang.pick(
                        "Install Fabric, NeoForge or Forge first to use Iris.",
                        "请先安装 Fabric、NeoForge 或 Forge 再使用 Iris。",
                    ),
                ),
            }
            return;
        }
        if !support.iris && support.optifine && !status.optifine {
            self.modal = Some(Modal::Confirm {
                title: lang.pick("OptiFine required", "需要 OptiFine").into(),
                lines: vec![
                    if lang == Lang::Chinese {
                        format!("{} 仅支持 OptiFine。", title)
                    } else {
                        format!("{} supports OptiFine only.", title)
                    },
                    lang.pick(
                        "Download and install OptiFine manually from https://optifine.net/downloads; the launcher does not run its installer.",
                        "请从 https://optifine.net/downloads 手动下载并安装 OptiFine；启动器不会运行它的安装器。",
                    )
                    .into(),
                ],
                action: ConfirmAction::Dismiss,
                danger: false,
            });
            return;
        }
        if support.is_empty() {
            self.log_and_toast(
                LogLevel::Warn,
                lang.pick(
                    "Shader loader support is unknown; check the project page.",
                    "光影加载器支持未知；请查看项目页面。",
                ),
            );
        }
    }

    fn open_client_setup(&mut self) {
        self.screen = Screen::Accounts;
        self.modal = Some(Modal::ClientSetup {
            client: Client::load(&self.game_dir),
            scroll: 0,
        });
    }

    fn show_login_choices(&mut self) {
        if Client::load(&self.game_dir).valid() {
            self.modal = Some(Modal::Login { selected: 0 });
        } else {
            self.open_client_setup();
        }
    }

    // Recheck at dispatch as the game directory may have changed since
    // rendering the chooser. Mouse and keyboard go through the same gate.
    fn request_login(&mut self, mode: LoginMode) -> AppCommand {
        if !Client::load(&self.game_dir).valid() {
            self.open_client_setup();
            return AppCommand::None;
        }
        AppCommand::Suspend(SuspendTask::Login(mode))
    }

    fn change_client(&mut self, value: Option<String>) {
        let lang = self.lang();
        let result = if let Some(value) = value {
            client::save(&self.game_dir, &value, true)
        } else {
            client::clear(&self.game_dir)
        };
        match result {
            Ok(()) => self.open_client_setup(),
            Err(e) => self.log_and_toast(
                LogLevel::Error,
                format!("{}: {e}", lang.pick("Setting unchanged", "设置未更改")),
            ),
        }
    }

    fn confirm_client(&mut self, value: Option<String>) {
        let lang = self.lang();
        let title = if value.is_some() {
            lang.pick("Replace saved client ID?", "替换本目录的客户端 ID？")
        } else {
            lang.pick("Clear saved client ID?", "清除本目录的客户端 ID？")
        };
        self.modal = Some(Modal::Confirm {
            title: title.into(),
            lines: vec![
                lang.pick("Accounts will not be deleted.", "不会删除账号。")
                    .into(),
                lang.pick("New app? Sign in again.", "更换应用后请重新登录。")
                    .into(),
                lang.pick(
                    "Environment > saved > build.",
                    "环境变量 > 本目录 > 编译值。",
                )
                .into(),
            ],
            action: ConfirmAction::ChangeClient(value),
            danger: true,
        });
    }
    fn handle_accounts_key(&mut self, key: KeyEvent) -> AppCommand {
        match key.code {
            KeyCode::Char(c @ ('y' | 'Y')) => {
                if self.job.as_ref().is_some_and(JobView::is_running)
                    || self.settings.active_version.is_none()
                {
                    self.toast(
                        LogLevel::Warn,
                        self.lang().pick(
                            "Choose an instance and finish the current task first",
                            "请先选择实例并等待当前任务完成",
                        ),
                    );
                    return AppCommand::None;
                }
                AppCommand::Suspend(SuspendTask::External(c == 'Y'))
            }
            KeyCode::Up => {
                if !self.accounts.is_empty() {
                    self.account_sel = self.account_sel.saturating_sub(1);
                    self.account_state.select(Some(self.account_sel));
                }
                AppCommand::None
            }
            KeyCode::Down => {
                if !self.accounts.is_empty() {
                    self.account_sel = (self.account_sel + 1).min(self.accounts.len() - 1);
                    self.account_state.select(Some(self.account_sel));
                }
                AppCommand::None
            }
            KeyCode::Char('a') => {
                self.open_offline_input();
                AppCommand::None
            }
            KeyCode::Char('m' | 'i') => {
                if self.job.as_ref().is_some_and(JobView::is_running) {
                    self.toast(
                        LogLevel::Warn,
                        self.lang()
                            .pick("Wait for the current task to finish", "请等待当前任务完成"),
                    );
                } else if key.code == KeyCode::Char('i') {
                    self.open_client_setup();
                } else {
                    self.show_login_choices();
                }
                AppCommand::None
            }
            KeyCode::Char('d') => {
                self.set_selected_default();
                AppCommand::None
            }
            KeyCode::Char('x') => {
                let lang = self.lang();
                self.modal = Some(Modal::Confirm {
                    title: lang.pick("Log out", "登出").into(),
                    lines: vec![
                        lang.pick(
                            "Remove all local accounts and stored Microsoft tokens?",
                            "移除所有本地账号和已保存的 Microsoft 令牌？",
                        )
                        .into(),
                        lang.pick(
                            "This does not revoke the session on Microsoft's servers.",
                            "这不会在 Microsoft 服务器端撤销会话。",
                        )
                        .into(),
                    ],
                    action: ConfirmAction::Logout,
                    danger: true,
                });
                AppCommand::None
            }
            KeyCode::Char('r') => {
                self.refresh_accounts();
                self.log_and_toast(
                    LogLevel::Info,
                    self.lang().pick("Accounts refreshed", "账号已刷新"),
                );
                AppCommand::None
            }
            _ => AppCommand::None,
        }
    }

    fn handle_settings_key(&mut self, key: KeyEvent) -> AppCommand {
        match key.code {
            KeyCode::Up => {
                self.settings_cursor = self.settings_cursor.saturating_sub(1);
                AppCommand::None
            }
            KeyCode::Down => {
                self.settings_cursor = (self.settings_cursor + 1).min(SETTINGS_ROWS - 1);
                AppCommand::None
            }
            KeyCode::Left => {
                self.settings_adjust(-1);
                AppCommand::None
            }
            KeyCode::Right => {
                self.settings_adjust(1);
                AppCommand::None
            }
            KeyCode::Enter => {
                self.settings_activate();
                AppCommand::None
            }
            KeyCode::Char('s') => {
                self.save_settings();
                AppCommand::None
            }
            KeyCode::Char('a') => {
                self.apply_auto_ram();
                AppCommand::None
            }
            KeyCode::Char('R') => {
                let lang = self.lang();
                self.modal = Some(Modal::Confirm {
                    title: lang.pick("Reset settings", "重置设置").into(),
                    lines: vec![
                        lang.pick(
                            "Restore every TUI preference to its default?",
                            "将所有 TUI 偏好恢复为默认值？",
                        )
                        .into(),
                        lang.pick("Your active version is kept.", "活跃版本会保留。")
                            .into(),
                    ],
                    action: ConfirmAction::ResetSettings,
                    danger: false,
                });
                AppCommand::None
            }
            _ => AppCommand::None,
        }
    }

    fn handle_about_key(&mut self, key: KeyEvent) -> AppCommand {
        match key.code {
            KeyCode::Char('g') => open_url(crate::GITHUB_REPO),
            KeyCode::Char('b') => open_url(crate::CODEBERG_REPO),
            _ => {}
        }
        AppCommand::None
    }

    fn handle_tools_key(&mut self, key: KeyEvent) -> AppCommand {
        match key.code {
            KeyCode::Up => {
                self.tools_cursor = self.tools_cursor.saturating_sub(1);
            }
            KeyCode::Down => {
                self.tools_cursor = (self.tools_cursor + 1).min(TOOLS_COUNT - 1);
            }
            KeyCode::Left | KeyCode::Char('[') => {
                if self.tools_cursor == 8 && !self.server_pings.is_empty() {
                    self.server_sel = self.server_sel.saturating_sub(1);
                } else if self.tools_cursor == 9 {
                    self.game_log_scroll = self.game_log_scroll.saturating_sub(10);
                }
            }
            KeyCode::Right | KeyCode::Char(']') => {
                if self.tools_cursor == 8 && !self.server_pings.is_empty() {
                    self.server_sel = (self.server_sel + 1).min(self.server_pings.len() - 1);
                } else if self.tools_cursor == 9 {
                    let max_scroll = self
                        .game_log
                        .as_ref()
                        .map(|s| s.lines.len().saturating_sub(1))
                        .unwrap_or(0);
                    self.game_log_scroll = (self.game_log_scroll + 10).min(max_scroll);
                }
            }
            KeyCode::PageUp => {
                if self.tools_cursor == 9 {
                    self.game_log_scroll = self.game_log_scroll.saturating_sub(15);
                } else {
                    self.tools_cursor = self.tools_cursor.saturating_sub(4);
                }
            }
            KeyCode::PageDown => {
                if self.tools_cursor == 9 {
                    let max_scroll = self
                        .game_log
                        .as_ref()
                        .map(|s| s.lines.len().saturating_sub(1))
                        .unwrap_or(0);
                    self.game_log_scroll = (self.game_log_scroll + 15).min(max_scroll);
                } else {
                    self.tools_cursor = (self.tools_cursor + 4).min(TOOLS_COUNT - 1);
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.run_selected_tool(),
            KeyCode::Char('d') => {
                self.tools_cursor = 0;
                self.begin_doctor();
            }
            KeyCode::Char('t') => {
                self.tools_cursor = 1;
                self.begin_speedtest();
            }
            KeyCode::Char('a') => {
                self.apply_speedtest_recommended();
            }
            KeyCode::Char('r') => {
                if self.tools_cursor == 9 {
                    self.begin_game_log();
                } else {
                    self.tools_cursor = 2;
                    self.confirm_repair(false);
                }
            }
            KeyCode::Char('R') => {
                self.tools_cursor = 3;
                self.confirm_repair(true);
            }
            KeyCode::Char('p') => {
                self.tools_cursor = 4;
                self.begin_prune_preview();
            }
            KeyCode::Char('y') => {
                self.confirm_apply_prune();
            }
            KeyCode::Char('c') => {
                self.tools_cursor = 5;
                self.run_crash_diagnose();
            }
            KeyCode::Char('S') => {
                self.tools_cursor = 8;
                self.begin_server_pings();
            }
            KeyCode::Char('P') => {
                self.tools_cursor = 8;
                self.open_ping_server_input();
            }
            KeyCode::Char('+') | KeyCode::Char('=') => {
                self.tools_cursor = 8;
                self.open_add_server_input();
            }
            KeyCode::Char('x') | KeyCode::Delete if self.tools_cursor == 8 => {
                self.remove_selected_server_bookmark();
            }
            KeyCode::Char('s') if self.tools_cursor == 8 => {
                self.set_selected_server_as_autojoin();
            }
            KeyCode::Char('L') => {
                self.tools_cursor = 9;
                self.begin_game_log();
            }
            KeyCode::Char('e') if self.tools_cursor == 9 => {
                self.game_log_errors_only = !self.game_log_errors_only;
                self.begin_game_log();
            }
            KeyCode::Char('u') => {
                self.tools_cursor = 10;
                self.begin_disk_stats();
            }
            _ => {}
        }
        AppCommand::None
    }

    pub fn run_selected_tool(&mut self) {
        match self.tools_cursor {
            0 => self.begin_doctor(),
            1 => self.begin_speedtest(),
            2 => self.confirm_repair(false),
            3 => self.confirm_repair(true),
            4 => {
                if self
                    .prune_plan
                    .as_ref()
                    .is_some_and(|plan| !plan.is_empty() && plan.unreadable.is_empty())
                {
                    self.confirm_apply_prune();
                } else {
                    self.begin_prune_preview();
                }
            }
            5 => self.run_crash_diagnose(),
            6 => self.confirm_install_java(21),
            7 => self.confirm_install_java(17),
            8 => self.begin_server_pings(),
            9 => self.begin_game_log(),
            10 => self.begin_disk_stats(),
            _ => {}
        }
    }

    pub fn execute_palette_command(&mut self, id: &str) -> AppCommand {
        match id {
            "play" => return self.play_active(),
            "download-version" => self.open_remote_picker(),
            "install-loader" => self.open_loader_picker(),
            "search-curseforge" => return self.open_curseforge(),
            "external-auth" => {
                self.screen = Screen::Accounts;
                return self.handle_accounts_key(KeyEvent::from(KeyCode::Char('y')));
            }
            "search-mods" => self.open_discover(DiscoverKind::Mods),
            "search-packs" => self.open_discover(DiscoverKind::ResourcePacks),
            "search-shaders" => self.open_discover(DiscoverKind::Shaders),
            "search-datapacks" => self.open_discover(DiscoverKind::DataPacks),
            "search-modpacks" => self.open_discover(DiscoverKind::Modpacks),
            "check-updates" => {
                self.screen = Screen::Mods;
                self.begin_update_check();
            }
            "import-modpack" => self.open_import_modpack_input(),
            "import-asset" => self.open_import_asset_input(),
            "backup-instance" => self.confirm_backup_instance(),
            "tool-doctor" => {
                self.screen = Screen::Tools;
                self.tools_cursor = 0;
                self.begin_doctor();
            }
            "tool-speedtest" => {
                self.screen = Screen::Tools;
                self.tools_cursor = 1;
                self.begin_speedtest();
            }
            "tool-repair" => {
                self.screen = Screen::Tools;
                self.tools_cursor = 2;
                self.confirm_repair(false);
            }
            "tool-repair-deep" => {
                self.screen = Screen::Tools;
                self.tools_cursor = 3;
                self.confirm_repair(true);
            }
            "tool-prune" => {
                self.screen = Screen::Tools;
                self.tools_cursor = 4;
                self.begin_prune_preview();
            }
            "tool-diagnose" => {
                self.screen = Screen::Tools;
                self.tools_cursor = 5;
                self.run_crash_diagnose();
            }
            "tool-servers" => {
                self.screen = Screen::Tools;
                self.tools_cursor = 8;
                self.begin_server_pings();
            }
            "tool-game-logs" => {
                self.screen = Screen::Tools;
                self.tools_cursor = 9;
                self.begin_game_log();
            }
            "tool-disk-stats" => {
                self.screen = Screen::Tools;
                self.tools_cursor = 10;
                self.begin_disk_stats();
            }
            "select" => self.open_installed_version_picker(),
            "instance-config" => self.open_instance_config_picker(),
            "game-options" => self.open_game_options_picker(),
            "mods-enable-all" => self.confirm_set_all_mods(true),
            "mods-disable-all" => self.confirm_set_all_mods(false),
            "export-logs" => self.export_activity_log(),
            "install-java-21" => self.confirm_install_java(21),
            "install-java-17" => self.confirm_install_java(17),
            "auto-ram" => self.apply_auto_ram(),
            "mode-cycle" => self.cycle_ux_mode(),
            "theme-cycle" => self.cycle_theme(),
            "lang-toggle" => {
                self.settings.language = self.lang().next().code().into();
                self.settings.normalize();
                self.settings_autosave_blocked = false;
                self.save_settings_silent();
                let lang = self.lang();
                self.toast(LogLevel::Info, lang.pick("Language: English", "语言：中文"));
            }
            "nav-dashboard" => self.screen = Screen::Dashboard,
            "nav-versions" => self.screen = Screen::Versions,
            "nav-mods" => self.screen = Screen::Mods,
            "nav-content" => self.screen = Screen::Content,
            "nav-accounts" => self.screen = Screen::Accounts,
            "nav-settings" => self.screen = Screen::Settings,
            "nav-logs" => self.screen = Screen::Logs,
            "nav-tools" => self.screen = Screen::Tools,
            "nav-about" => self.screen = Screen::About,
            "help" => self.modal = Some(Modal::Help { scroll: 0 }),
            _ => {}
        }
        AppCommand::None
    }

    fn handle_logs_key(&mut self, key: KeyEvent) -> AppCommand {
        let page = 12;
        let visible_len = self.filtered_log_indices().len();
        match key.code {
            KeyCode::Up => {
                self.log_follow = false;
                self.log_offset = (self.log_offset + 1).min(visible_len.saturating_sub(1));
                AppCommand::None
            }
            KeyCode::Down => {
                self.log_offset = self.log_offset.saturating_sub(1);
                if self.log_offset == 0 {
                    self.log_follow = true;
                }
                AppCommand::None
            }
            KeyCode::PageUp => {
                self.log_follow = false;
                self.log_offset = (self.log_offset + page).min(visible_len.saturating_sub(1));
                AppCommand::None
            }
            KeyCode::PageDown => {
                self.log_offset = self.log_offset.saturating_sub(page);
                if self.log_offset == 0 {
                    self.log_follow = true;
                }
                AppCommand::None
            }
            KeyCode::Home | KeyCode::Char('g') => {
                self.log_follow = false;
                self.log_offset = visible_len.saturating_sub(1);
                AppCommand::None
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.log_follow = true;
                self.log_offset = 0;
                AppCommand::None
            }
            KeyCode::Char('f') => {
                self.log_follow = !self.log_follow;
                if self.log_follow {
                    self.log_offset = 0;
                }
                AppCommand::None
            }
            KeyCode::Char('/') => {
                self.log_filtering = true;
                AppCommand::None
            }
            KeyCode::Char('e') => {
                self.log_min_level = (self.log_min_level + 1) % 3;
                self.log_offset = 0;
                self.log_follow = true;
                let lang = self.lang();
                let label = match self.log_min_level {
                    1 => lang.pick("Filter: Warnings & Errors", "筛选：警告与错误"),
                    2 => lang.pick("Filter: Errors only", "筛选：仅错误"),
                    _ => lang.pick("Filter: All levels", "筛选：全部级别"),
                };
                self.toast(LogLevel::Info, label);
                AppCommand::None
            }
            KeyCode::Char('w') => {
                self.export_activity_log();
                AppCommand::None
            }
            KeyCode::Char('c') => {
                let lang = self.lang();
                self.modal = Some(Modal::Confirm {
                    title: lang.pick("Clear activity", "清空活动").into(),
                    lines: vec![lang
                        .pick(
                            "Clear all entries from the activity log?",
                            "清空活动日志中的所有条目？",
                        )
                        .into()],
                    action: ConfirmAction::ClearLogs,
                    danger: false,
                });
                AppCommand::None
            }
            _ => AppCommand::None,
        }
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> AppCommand {
        if self.search.detail.open {
            return self.handle_search_detail_key(key);
        }
        if key.code == KeyCode::Esc {
            self.search.open = false;
            return AppCommand::None;
        }
        if key.code == KeyCode::Tab {
            self.search.focus = match self.search.focus {
                SearchFocus::Input => SearchFocus::Results,
                SearchFocus::Results => SearchFocus::Input,
            };
            return AppCommand::None;
        }
        match self.search.focus {
            SearchFocus::Input => match key.code {
                KeyCode::Enter => self.submit_search(),
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.search.input.clear();
                }
                KeyCode::Char(ch) if text_modifier(key.modifiers) => {
                    self.search.input.insert_char(ch);
                }
                KeyCode::Backspace => self.search.input.backspace(),
                KeyCode::Delete => self.search.input.delete(),
                KeyCode::Left => self.search.input.left(),
                KeyCode::Right => self.search.input.right(),
                KeyCode::Home => self.search.input.home(),
                KeyCode::End => self.search.input.end(),
                KeyCode::Up | KeyCode::Down if !self.search.results.is_empty() => {
                    self.search.focus = SearchFocus::Results;
                }
                _ => {}
            },
            SearchFocus::Results => match key.code {
                KeyCode::Up => {
                    if !self.search.results.is_empty() {
                        self.search.selected = self.search.selected.saturating_sub(1);
                        self.search.list_state.select(Some(self.search.selected));
                    }
                }
                KeyCode::Down => {
                    if !self.search.results.is_empty() {
                        self.search.selected =
                            (self.search.selected + 1).min(self.search.results.len() - 1);
                        self.search.list_state.select(Some(self.search.selected));
                    }
                }
                KeyCode::Enter | KeyCode::Right => self.open_selected_search_detail(),
                KeyCode::Char('I') => self.confirm_search_install(),
                KeyCode::Char('t') => self.switch_discover_kind(self.search.kind.next()),
                KeyCode::Char('T') => self.switch_discover_kind(self.search.kind.previous()),
                KeyCode::Char('o') => {
                    if let Some(hit) = self.search.results.get(self.search.selected) {
                        open_url(&format!(
                            "https://modrinth.com/{}/{}",
                            self.search.kind.modrinth_path(),
                            hit.slug
                        ));
                    }
                }
                KeyCode::Char('[') => self.page_search(-1),
                KeyCode::Char(']') => self.page_search(1),
                KeyCode::Char('b') => self.browse_search(),
                KeyCode::Char('c') => self.cycle_search_category(),
                KeyCode::Char('r') => self.request_discover(),
                KeyCode::Char('i') | KeyCode::Char('/') => self.search.focus = SearchFocus::Input,
                _ => {}
            },
        }
        AppCommand::None
    }

    fn handle_search_detail_key(&mut self, key: KeyEvent) -> AppCommand {
        match key.code {
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Left => self.close_or_pop_detail(),
            KeyCode::Up => self.search.detail.move_selection(-1),
            KeyCode::Down => self.search.detail.move_selection(1),
            KeyCode::PageUp => self.search.detail.move_selection(-8),
            KeyCode::PageDown => self.search.detail.move_selection(8),
            KeyCode::Home => self.search.detail.move_selection(isize::MIN / 2),
            KeyCode::End => self.search.detail.move_selection(isize::MAX / 2),
            KeyCode::Char('m') => self.search.detail.cycle_mc_filter(),
            KeyCode::Char('l') => self.search.detail.cycle_loader_filter(),
            KeyCode::Char('c') => self.search.detail.cycle_channel(),
            KeyCode::Char('s') => self.search.detail.cycle_sort(),
            KeyCode::Char('a') => self.search.detail.toggle_compatible_only(),
            KeyCode::Enter => self.confirm_detail_version_install(false),
            KeyCode::Char('R') => self.confirm_detail_version_install(true),
            KeyCode::Char('d') | KeyCode::Tab => {
                let dep_count = self.search.detail.inspectable_deps().len();
                if dep_count > 0 {
                    self.search.detail.dep_cursor = (self.search.detail.dep_cursor + 1) % dep_count;
                }
            }
            KeyCode::Char('g') => {
                let target = {
                    let deps = self.search.detail.inspectable_deps();
                    deps.get(self.search.detail.dep_cursor)
                        .or_else(|| deps.first())
                        .map(|d| {
                            (
                                d.slug
                                    .clone()
                                    .or_else(|| d.project_id.clone())
                                    .unwrap_or_default(),
                                d.title.clone(),
                            )
                        })
                        .filter(|(s, _)| !s.is_empty())
                };
                if let Some((slug, title)) = target {
                    self.drill_into_dependency(slug, title);
                } else {
                    self.toast(
                        LogLevel::Info,
                        self.lang().pick(
                            "Selected version has no inspectable Modrinth dependencies",
                            "所选版本没有可跳转查看的 Modrinth 依赖项",
                        ),
                    );
                }
            }
            KeyCode::Char('o') => {
                if let Some(detail) = self.search.detail.detail.as_ref() {
                    open_url(&detail.project_url);
                } else if !self.search.detail.slug.is_empty() {
                    open_url(&format!(
                        "https://modrinth.com/{}/{}",
                        self.search.kind.modrinth_path(),
                        self.search.detail.slug
                    ));
                }
            }
            KeyCode::Char('r') => {
                let slug = self.search.detail.slug.clone();
                let title = self.search.detail.title.clone();
                if !slug.is_empty() {
                    self.open_project_detail(slug, title, false);
                }
            }
            _ => {}
        }
        AppCommand::None
    }

    fn handle_modal_key(&mut self, key: KeyEvent) -> AppCommand {
        let Some(mut modal) = self.modal.take() else {
            return AppCommand::None;
        };
        // Keep enough of an input dialog to restore it verbatim when validation
        // fails, so the user can correct the value instead of losing context.
        let input_snapshot = match &modal {
            Modal::Input {
                title,
                hint,
                input,
                action,
                ..
            } => Some((
                title.clone(),
                hint.clone(),
                *action,
                input.value().to_string(),
            )),
            _ => None,
        };
        let mut request: Option<ModalRequest> = None;
        let mut close = false;
        match &mut modal {
            Modal::Help { scroll } => match key.code {
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::F(1) | KeyCode::Char('q') => {
                    close = true
                }
                KeyCode::Home => *scroll = 0,
                KeyCode::End => *scroll = usize::MAX,
                KeyCode::Up => *scroll = scroll.saturating_sub(1),
                KeyCode::Down => *scroll = scroll.saturating_add(1),
                KeyCode::PageUp => *scroll = scroll.saturating_sub(8),
                KeyCode::PageDown => *scroll = scroll.saturating_add(8),
                _ => {}
            },
            Modal::Confirm { action, .. } => match key.code {
                KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => {
                    request = Some(ModalRequest::Confirm(action.clone()));
                    close = true;
                }
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => close = true,
                _ => {}
            },
            Modal::Input { input, action, .. } => match key.code {
                KeyCode::Esc => close = true,
                KeyCode::Enter => {
                    request = Some(ModalRequest::Input(*action, input.value().to_string()));
                }
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    input.kill_to_start();
                }
                KeyCode::Char(ch) if text_modifier(key.modifiers) => input.insert_char(ch),
                KeyCode::Backspace => input.backspace(),
                KeyCode::Delete => input.delete(),
                KeyCode::Left => input.left(),
                KeyCode::Right => input.right(),
                KeyCode::Home => input.home(),
                KeyCode::End => input.end(),
                _ => {}
            },
            Modal::Picker(picker) => match key.code {
                KeyCode::Esc => close = true,
                KeyCode::Up => picker.move_selection(-1),
                KeyCode::Down => picker.move_selection(1),
                KeyCode::PageUp => picker.page(-1),
                KeyCode::PageDown => picker.page(1),
                KeyCode::Enter => {
                    if let Some(item) = picker.selected_item() {
                        request = Some(ModalRequest::Pick(picker.kind, item.id.clone()));
                        close = true;
                    }
                }
                KeyCode::Char('r') if picker.kind == PickerKind::RemoteVersions => {
                    request = Some(ModalRequest::ReloadManifest);
                }
                KeyCode::Backspace => {
                    picker.input.backspace();
                    picker.refilter();
                }
                KeyCode::Delete => {
                    picker.input.delete();
                    picker.refilter();
                }
                KeyCode::Left => picker.input.left(),
                KeyCode::Right => picker.input.right(),
                KeyCode::Home => picker.input.home(),
                KeyCode::End => picker.input.end(),
                KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    picker.input.kill_to_start();
                    picker.refilter();
                }
                KeyCode::Char(ch) if text_modifier(key.modifiers) => {
                    picker.input.insert_char(ch);
                    picker.refilter();
                }
                _ => {}
            },
            Modal::ClientSetup { client, scroll } => match key.code {
                KeyCode::Esc => close = true,
                KeyCode::Up => *scroll = scroll.saturating_sub(1),
                KeyCode::Down => *scroll = scroll.saturating_add(1),
                KeyCode::PageUp => *scroll = scroll.saturating_sub(6),
                KeyCode::PageDown => *scroll = scroll.saturating_add(6),
                KeyCode::Home => *scroll = 0,
                KeyCode::End => *scroll = usize::MAX,
                KeyCode::Char('a') => {
                    self.open_offline_input();
                    return AppCommand::None;
                }
                KeyCode::Char('m') if client.valid() => {
                    self.show_login_choices();
                    return AppCommand::None;
                }
                KeyCode::Char('x') if client.saved => {
                    self.confirm_client(None);
                    return AppCommand::None;
                }
                KeyCode::Enter if client.source != Source::Environment => {
                    let lang = self.lang();
                    self.modal = Some(Modal::Input {
                        title: lang
                            .pick("Application (client) ID", "应用程序（客户端）ID")
                            .into(),
                        hint: lang
                            .pick(
                                "UUID only · never a secret · Ctrl+U clear",
                                "只填 UUID，勿填密钥 · Ctrl+U 清空",
                            )
                            .into(),
                        input: TextInput::new("").with_max_chars(64),
                        action: InputAction::MicrosoftClient,
                        error: None,
                    });
                    return AppCommand::None;
                }
                _ => {}
            },
            Modal::Login { selected } => match key.code {
                KeyCode::Char('i') => {
                    self.open_client_setup();
                    return AppCommand::None;
                }
                KeyCode::Esc => close = true,
                KeyCode::Up | KeyCode::Left => *selected = selected.saturating_sub(1),
                KeyCode::Down | KeyCode::Right => *selected = (*selected + 1).min(1),
                KeyCode::Enter => {
                    let mode = if *selected == 0 {
                        LoginMode::Browser
                    } else {
                        LoginMode::ManualBrowser
                    };
                    request = Some(ModalRequest::Login(mode));
                    close = true;
                }
                _ => {}
            },
            Modal::CommandPalette(palette) => {
                let lang = self.lang();
                match key.code {
                    KeyCode::Esc => close = true,
                    KeyCode::Char('p') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        close = true;
                    }
                    KeyCode::Up => palette.move_selection(-1),
                    KeyCode::Down => palette.move_selection(1),
                    KeyCode::PageUp => palette.move_selection(-6),
                    KeyCode::PageDown => palette.move_selection(6),
                    KeyCode::Enter => {
                        if let Some(cmd) = palette.selected_command(lang) {
                            request = Some(ModalRequest::Command(cmd.id));
                            close = true;
                        }
                    }
                    KeyCode::Backspace => {
                        palette.input.backspace();
                        palette.refilter(lang);
                    }
                    KeyCode::Delete => {
                        palette.input.delete();
                        palette.refilter(lang);
                    }
                    KeyCode::Left => palette.input.left(),
                    KeyCode::Right => palette.input.right(),
                    KeyCode::Home => palette.input.home(),
                    KeyCode::End => palette.input.end(),
                    KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        palette.input.kill_to_start();
                        palette.refilter(lang);
                    }
                    KeyCode::Char(ch) if text_modifier(key.modifiers) => {
                        palette.input.insert_char(ch);
                        palette.refilter(lang);
                    }
                    _ => {}
                }
            }
            Modal::DropImport(ref mut state) => match key.code {
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => close = true,
                KeyCode::Up => {
                    state.selected = state.selected.saturating_sub(1);
                }
                KeyCode::Down => {
                    if !state.assets.is_empty() {
                        state.selected = (state.selected + 1).min(state.assets.len() - 1);
                    }
                }
                KeyCode::Char('l') | KeyCode::Char('L') => {
                    state.install_loader = !state.install_loader;
                }
                KeyCode::Char('e') | KeyCode::Char('E') => {
                    state.enable_packs = !state.enable_packs;
                }
                KeyCode::Enter | KeyCode::Char('y') | KeyCode::Char('Y') => {
                    request = Some(ModalRequest::ConfirmDropImport);
                    close = true;
                }
                _ => {}
            },
        }
        let drop_snapshot = if matches!(request, Some(ModalRequest::ConfirmDropImport)) {
            match modal {
                Modal::DropImport(state) => Some(state),
                _ => None,
            }
        } else {
            if !close {
                self.modal = Some(modal);
            }
            None
        };
        match request {
            Some(ModalRequest::ConfirmDropImport) => {
                if let Some(state) = drop_snapshot {
                    self.confirm_drop_import(state);
                }
                return AppCommand::None;
            }
            Some(ModalRequest::Confirm(action)) => {
                let suspend = self.apply_confirm(action);
                return suspend;
            }
            Some(ModalRequest::Command(cmd_id)) => {
                return self.execute_palette_command(cmd_id);
            }
            Some(ModalRequest::Input(action, value)) => match self.apply_input(action, &value) {
                Ok(()) => {
                    if matches!(self.modal, Some(Modal::Input { .. })) {
                        self.modal = None;
                    }
                }
                Err(error) => {
                    if let Some((title, hint, action, value)) = input_snapshot {
                        self.modal = Some(Modal::Input {
                            title,
                            hint,
                            input: TextInput::new(value),
                            action,
                            error: Some(error),
                        });
                    } else {
                        self.modal = Some(Modal::Input {
                            title: "Input".into(),
                            hint: String::new(),
                            input: TextInput::new(value),
                            action,
                            error: Some(error),
                        });
                    }
                }
            },
            Some(ModalRequest::Pick(kind, id)) => {
                self.apply_pick(kind, &id);
            }
            Some(ModalRequest::ReloadManifest) => {
                let lang = self.lang();
                self.modal = Some(Modal::Picker(PickerState::new(
                    lang.pick("Download Minecraft", "下载 Minecraft"),
                    lang.pick(
                        "Pick a version to download · r refresh · esc close",
                        "选择要下载的版本 · r 刷新 · esc 关闭",
                    ),
                    PickerKind::RemoteVersions,
                    Vec::new(),
                )));
                self.request_manifest(true);
            }
            Some(ModalRequest::Login(mode)) => {
                return self.request_login(mode);
            }
            None => {}
        }
        AppCommand::None
    }

    fn request_manifest(&mut self, force: bool) {
        if !force {
            if let Some(items) = self.remote_versions.clone() {
                if let Some(Modal::Picker(picker)) = self.modal.as_mut() {
                    picker.set_items(items);
                    picker.loading = false;
                    picker.error = None;
                }
                return;
            }
        }
        let request = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1);
        self.manifest_request = request;
        if let Some(Modal::Picker(picker)) = self.modal.as_mut() {
            picker.loading = true;
            picker.error = None;
        }
        jobs::start_manifest(self.tx.clone(), request, self.game_dir.clone());
    }

    fn apply_confirm(&mut self, action: ConfirmAction) -> AppCommand {
        match action {
            ConfirmAction::Quit => {
                progress::request_cancel();
                self.quit = true;
                AppCommand::None
            }
            ConfirmAction::UninstallMod(file) => {
                if let Some(version) = self.settings.active_version.clone() {
                    let removed = ModManager::new(&self.game_dir).uninstall_mod(&file, &version);
                    if removed.is_empty() {
                        self.log_and_toast(
                            LogLevel::Error,
                            self.lang()
                                .pick("Could not remove that mod", "无法移除该模组"),
                        );
                    } else {
                        self.refresh_mods();
                        let message = if self.lang() == Lang::Chinese {
                            format!("已移除 {}", removed.join(", "))
                        } else {
                            format!("Removed {}", removed.join(", "))
                        };
                        self.log_and_toast(LogLevel::Ok, message);
                    }
                }
                AppCommand::None
            }
            ConfirmAction::Logout => {
                match AccountManager::logout_metadata(&self.game_dir) {
                    Ok(()) => {
                        self.refresh_accounts();
                        self.log_and_toast(
                            LogLevel::Ok,
                            self.lang().pick("Local accounts cleared", "本地账号已清除"),
                        );
                    }
                    Err(error) => {
                        let prefix = self.lang().pick("Logout", "登出");
                        self.log_and_toast(LogLevel::Error, format!("{prefix}: {error}"))
                    }
                }
                AppCommand::None
            }
            ConfirmAction::ClearLogs => {
                self.logs.clear();
                self.log_offset = 0;
                self.log_follow = true;
                self.toast(
                    LogLevel::Ok,
                    self.lang().pick("Activity cleared", "活动日志已清空"),
                );
                AppCommand::None
            }
            ConfirmAction::DownloadVersion(version) => {
                self.begin_download(version);
                AppCommand::None
            }
            ConfirmAction::InstallLoader(loader) => {
                self.begin_loader_install(loader);
                AppCommand::None
            }
            ConfirmAction::InstallMod {
                slug,
                title,
                version_id,
                loader_override,
            } => {
                self.search.open = false;
                self.begin_mod_install(slug, title, version_id, loader_override);
                AppCommand::None
            }
            ConfirmAction::ResetInstance(target) => {
                let manager = InstanceManager::new(&self.game_dir);
                let mut marker = manager.read_config(&target);
                marker.clear_overrides();
                if let Err(e) = manager.write_config(&target, &marker) {
                    self.log_and_toast(LogLevel::Error, e.to_string());
                } else {
                    self.refresh_local();
                    self.log_and_toast(
                        LogLevel::Ok,
                        format!(
                            "{} · {target}",
                            self.lang().pick("Overrides cleared", "已清除独立设置")
                        ),
                    );
                }
                AppCommand::None
            }
            ConfirmAction::ResetSettings => {
                self.reset_settings();
                AppCommand::None
            }
            ConfirmAction::RemoveVersion(version) => {
                if self.job.as_ref().is_some_and(JobView::is_running) {
                    self.toast(
                        LogLevel::Warn,
                        self.lang()
                            .pick("Wait for the current task to finish", "请等待当前任务完成"),
                    );
                    return AppCommand::None;
                }
                let lang = self.lang();
                let id = self.next_job_id;
                self.next_job_id += 1;
                self.show_job_panel = true;
                self.job = Some(JobView::new(
                    id,
                    if lang == Lang::Chinese {
                        format!("删除 {version}")
                    } else {
                        format!("Remove {version}")
                    },
                ));
                progress::reset_cancel();
                progress::set_job(id);
                jobs::start_remove_version(
                    self.tx.clone(),
                    id,
                    self.game_dir.clone(),
                    version.clone(),
                );
                AppCommand::None
            }
            ConfirmAction::ApplyUpdates => {
                self.begin_apply_updates();
                AppCommand::None
            }
            ConfirmAction::DeleteSave(folder) => {
                let lang = self.lang();
                let Some(version) = self.settings.active_version.clone() else {
                    return AppCommand::None;
                };
                match crate::content::ContentManager::new(&self.game_dir)
                    .delete_save(&version, &folder)
                {
                    Ok(freed) => {
                        self.refresh_content();
                        let message = if lang == Lang::Chinese {
                            format!("已删除存档 {folder}，释放 {}", theme::format_bytes(freed))
                        } else {
                            format!(
                                "Deleted world {folder} ({} freed)",
                                theme::format_bytes(freed)
                            )
                        };
                        self.log_and_toast(LogLevel::Ok, message);
                    }
                    Err(error) => {
                        let prefix = lang.pick("Delete failed", "删除失败");
                        self.log_and_toast(LogLevel::Error, format!("{prefix}: {error}"));
                    }
                }
                AppCommand::None
            }
            ConfirmAction::DeleteResourcePack(file) => {
                let lang = self.lang();
                let Some(version) = self.settings.active_version.clone() else {
                    return AppCommand::None;
                };
                match crate::content::ContentManager::new(&self.game_dir)
                    .delete_resourcepack(&version, &file)
                {
                    Ok(freed) => {
                        self.refresh_content();
                        let message = if lang == Lang::Chinese {
                            format!("已删除资源包 {file}，释放 {}", theme::format_bytes(freed))
                        } else {
                            format!(
                                "Deleted resource pack {file} ({} freed)",
                                theme::format_bytes(freed)
                            )
                        };
                        self.log_and_toast(LogLevel::Ok, message);
                    }
                    Err(error) => {
                        let prefix = lang.pick("Delete failed", "删除失败");
                        self.log_and_toast(LogLevel::Error, format!("{prefix}: {error}"));
                    }
                }
                AppCommand::None
            }
            ConfirmAction::DeleteShader(file) => {
                let lang = self.lang();
                let Some(version) = self.settings.active_version.clone() else {
                    return AppCommand::None;
                };
                match crate::content::ContentManager::new(&self.game_dir)
                    .delete_shader(&version, &file)
                {
                    Ok(freed) => {
                        self.refresh_content();
                        let message = if lang == Lang::Chinese {
                            format!("已删除光影包 {file}，释放 {}", theme::format_bytes(freed))
                        } else {
                            format!(
                                "Deleted shader pack {file} ({} freed)",
                                theme::format_bytes(freed)
                            )
                        };
                        self.log_and_toast(LogLevel::Ok, message);
                    }
                    Err(error) => {
                        let prefix = lang.pick("Delete failed", "删除失败");
                        self.log_and_toast(LogLevel::Error, format!("{prefix}: {error}"));
                    }
                }
                AppCommand::None
            }
            ConfirmAction::InstallResourcePack {
                slug,
                title,
                version_id,
            } => {
                self.search.open = false;
                self.begin_install_resourcepack(slug, title, version_id);
                AppCommand::None
            }
            ConfirmAction::InstallShader {
                slug,
                title,
                version_id,
                support,
            } => {
                self.search.open = false;
                self.begin_install_shader(slug, title, version_id, support);
                AppCommand::None
            }
            ConfirmAction::InstallDataPack {
                slug,
                title,
                version_id,
            } => {
                self.search.open = false;
                self.begin_install_datapack(slug, title, version_id);
                AppCommand::None
            }
            ConfirmAction::InstallModpack {
                slug,
                title,
                version_id,
            } => {
                self.search.open = false;
                self.begin_install_modpack_remote(slug, title, version_id);
                AppCommand::None
            }
            ConfirmAction::InstallOptimizations => {
                self.begin_optimize_mods();
                AppCommand::None
            }
            ConfirmAction::BackupInstance(instance) => {
                self.begin_backup_instance(instance);
                AppCommand::None
            }
            ConfirmAction::Repair { deep } => {
                self.begin_repair(deep);
                AppCommand::None
            }
            ConfirmAction::ApplyPrune => {
                self.begin_prune_apply();
                AppCommand::None
            }
            ConfirmAction::InstallJava(major) => {
                self.begin_install_java(major);
                AppCommand::None
            }
            ConfirmAction::SetAllMods(enable) => {
                let lang = self.lang();
                if let Some(version) = self.settings.active_version.clone() {
                    let changed =
                        ModManager::new(&self.game_dir).set_all_mods_enabled(&version, enable);
                    self.refresh_mods();
                    self.refresh_local();
                    let message = if lang == Lang::Chinese {
                        format!(
                            "已批量{} {changed} 个模组",
                            if enable { "启用" } else { "禁用" }
                        )
                    } else {
                        format!(
                            "{} {changed} mod(s)",
                            if enable { "Enabled" } else { "Disabled" }
                        )
                    };
                    self.log_and_toast(LogLevel::Ok, message);
                }
                AppCommand::None
            }
            ConfirmAction::ChangeClient(value) => {
                self.change_client(value);
                AppCommand::None
            }
            ConfirmAction::Dismiss => AppCommand::None,
        }
    }

    fn apply_input(&mut self, action: InputAction, value: &str) -> Result<(), String> {
        match action {
            InputAction::MicrosoftClient => {
                let lang = self.lang();
                let id = crate::auth::validate_client(value).map_err(|_| {
                    lang.pick(
                        "Invalid UUID · Ctrl+U to clear",
                        "UUID 格式错误 · Ctrl+U 清空",
                    )
                    .to_string()
                })?;
                let current = Client::load(&self.game_dir);
                if current.source == Source::Environment {
                    self.open_client_setup();
                } else if current.saved {
                    self.confirm_client(Some(id.to_owned()));
                } else {
                    client::save(&self.game_dir, id, false).map_err(|_| {
                        lang.pick(
                            "Not saved · check directory access",
                            "未保存 · 请检查目录权限",
                        )
                        .to_string()
                    })?;
                    self.open_client_setup();
                }
                Ok(())
            }
            InputAction::OfflineName => {
                let name = value.trim();
                AccountManager::set_offline_metadata(&self.game_dir, name)
                    .map_err(|e| e.to_string())?;
                self.refresh_accounts();
                let message = if self.lang() == Lang::Chinese {
                    format!("离线账号「{name}」已保存")
                } else {
                    format!("Offline account '{name}' saved")
                };
                self.log_and_toast(LogLevel::Ok, message);
                Ok(())
            }
            InputAction::JavaPath => {
                let lang = self.lang();
                let (resolved, major) = resolve_java_setting(value.trim(), lang)?;
                self.settings.java = resolved.clone();
                self.settings.normalize();
                self.settings_autosave_blocked = false;
                self.save_settings_silent();
                let message = if resolved.is_empty() {
                    lang.pick("Java will be auto-detected", "Java 将自动检测")
                        .to_string()
                } else if let Some(major) = major {
                    if lang == Lang::Chinese {
                        format!("已选择 Java {major}：{resolved}")
                    } else {
                        format!("Java {major} selected: {resolved}")
                    }
                } else if lang == Lang::Chinese {
                    format!("Java 路径已设为 {resolved}")
                } else {
                    format!("Java path set to {resolved}")
                };
                self.toast(LogLevel::Ok, message);
                Ok(())
            }
            InputAction::JvmArgs => {
                let lang = self.lang();
                let trimmed = value.trim();
                let args = crate::split_args(trimmed)?;
                self.settings.jvm_args = trimmed.to_string();
                self.settings.normalize();
                self.settings_autosave_blocked = false;
                self.save_settings_silent();
                let message = if args.is_empty() {
                    lang.pick("JVM arguments cleared", "JVM 参数已清空")
                        .to_string()
                } else if lang == Lang::Chinese {
                    format!("已保存 {} 个 JVM 参数", args.len())
                } else {
                    format!("{} JVM argument(s) saved", args.len())
                };
                self.toast(LogLevel::Ok, message);
                Ok(())
            }
            InputAction::RenameVersion => {
                let lang = self.lang();
                let from = self
                    .rename_source
                    .clone()
                    .ok_or_else(|| lang.pick("No instance selected", "未选择实例").to_string())?;
                let to = value.trim();
                crate::util::validate_component(to)?;
                if from == to {
                    self.rename_source = None;
                    return Ok(());
                }
                InstanceManager::new(&self.game_dir)
                    .rename(&from, to)
                    .map_err(|error| error.to_string())?;
                self.rename_source = None;
                if self.settings.active_version.as_deref() == Some(from.as_str()) {
                    self.settings.active_version = Some(to.to_string());
                    self.save_settings_silent();
                }
                self.refresh_local();
                let message = if lang == Lang::Chinese {
                    format!("实例已重命名：{from} -> {to}")
                } else {
                    format!("Instance renamed: {from} -> {to}")
                };
                self.log_and_toast(LogLevel::Ok, message);
                Ok(())
            }
            InputAction::CopyVersion => {
                let lang = self.lang();
                let from = self
                    .copy_source
                    .clone()
                    .ok_or_else(|| lang.pick("No instance selected", "未选择实例").to_string())?;
                let to = value.trim().to_string();
                crate::util::validate_component(&to)?;
                if self.job.as_ref().is_some_and(JobView::is_running) {
                    return Err(lang
                        .pick("Wait for the current task to finish", "请等待当前任务完成")
                        .to_string());
                }
                self.copy_source = None;
                let id = self.next_job_id;
                self.next_job_id += 1;
                self.show_job_panel = true;
                self.job = Some(JobView::new(
                    id,
                    if lang == Lang::Chinese {
                        format!("复制 {from} -> {to}")
                    } else {
                        format!("Copy {from} -> {to}")
                    },
                ));
                progress::reset_cancel();
                progress::set_job(id);
                jobs::start_copy_version(self.tx.clone(), id, self.game_dir.clone(), from, to);
                Ok(())
            }
            InputAction::ImportSave => {
                let lang = self.lang();
                let raw = value.trim();
                if raw.is_empty() {
                    return Err(lang
                        .pick("World archive path is empty", "存档压缩包路径为空")
                        .to_string());
                }
                let path = crate::util::absolute_path(std::path::Path::new(raw))
                    .map_err(|error| error.to_string())?;
                if !path.is_file() {
                    return Err(if lang == Lang::Chinese {
                        format!("找不到存档压缩包：{}", path.display())
                    } else {
                        format!("World archive not found: {}", path.display())
                    });
                }
                self.begin_import_save(path);
                Ok(())
            }
            InputAction::ImportResourcePack => {
                let lang = self.lang();
                let raw = value.trim();
                if raw.is_empty() {
                    return Err(lang
                        .pick("Resource pack path is empty", "资源包路径为空")
                        .to_string());
                }
                let path = crate::util::absolute_path(std::path::Path::new(raw))
                    .map_err(|error| error.to_string())?;
                if !path.exists() {
                    return Err(if lang == Lang::Chinese {
                        format!("找不到资源包：{}", path.display())
                    } else {
                        format!("Resource pack not found: {}", path.display())
                    });
                }
                self.begin_import_resourcepack(path);
                Ok(())
            }
            InputAction::ImportShader => {
                let lang = self.lang();
                let raw = value.trim();
                if raw.is_empty() {
                    return Err(lang
                        .pick("Shader pack path is empty", "光影包路径为空")
                        .to_string());
                }
                let path = crate::util::absolute_path(std::path::Path::new(raw))
                    .map_err(|error| error.to_string())?;
                if !path.exists() {
                    return Err(if lang == Lang::Chinese {
                        format!("找不到光影包：{}", path.display())
                    } else {
                        format!("Shader pack not found: {}", path.display())
                    });
                }
                self.begin_import_shader(path);
                Ok(())
            }
            InputAction::ExportModpack => {
                let lang = self.lang();
                let id = self
                    .export_source
                    .clone()
                    .ok_or_else(|| lang.pick("No instance selected", "未选择实例").to_string())?;
                let raw = value.trim();
                if raw.is_empty() {
                    return Err(lang
                        .pick("Output path is empty", "输出路径为空")
                        .to_string());
                }
                let mut path = std::path::PathBuf::from(raw);
                if !path.is_absolute() {
                    path = self.game_dir.join(path);
                }
                if !path
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(".mrpack")
                {
                    path.set_extension("mrpack");
                }
                self.begin_export_modpack(id, path);
                self.export_source = None;
                Ok(())
            }
            InputAction::ImportModpack => {
                let lang = self.lang();
                let raw = value.trim();
                if raw.is_empty() {
                    return Err(lang
                        .pick(
                            "Modpack (.mrpack / .zip) path is empty",
                            "整合包（.mrpack / .zip）路径为空",
                        )
                        .to_string());
                }
                let cleaned = crate::asset_import::unwrap_single_dropped_path(raw)
                    .unwrap_or_else(|| raw.to_string());
                let path = crate::util::absolute_path(std::path::Path::new(&cleaned))
                    .map_err(|error| error.to_string())?;
                if !path.is_file() {
                    return Err(if lang == Lang::Chinese {
                        format!("找不到整合包文件：{}", path.display())
                    } else {
                        format!("Modpack file not found: {}", path.display())
                    });
                }
                self.begin_import_modpack(path);
                Ok(())
            }
            InputAction::ImportAsset => {
                let lang = self.lang();
                let raw = value.trim();
                if raw.is_empty() {
                    return Err(lang
                        .pick("File or folder path is empty", "文件或目录路径为空")
                        .to_string());
                }
                let parsed = crate::asset_import::parse_dropped_paths(raw);
                let paths: Vec<std::path::PathBuf> = if parsed.is_empty() {
                    vec![std::path::PathBuf::from(raw)]
                } else {
                    parsed
                };
                let existing: Vec<std::path::PathBuf> = paths
                    .into_iter()
                    .filter_map(|p| crate::util::absolute_path(&p).ok())
                    .filter(|p| p.exists())
                    .collect();
                if existing.is_empty() {
                    return Err(lang
                        .pick(
                            "Path not found — check the path or drag-and-drop directly",
                            "找不到路径 — 请检查路径或直接拖放文件到终端",
                        )
                        .to_string());
                }
                self.open_drop_import(existing);
                Ok(())
            }
            field @ (InputAction::InstanceJava
            | InputAction::InstanceJvm
            | InputAction::InstanceGc
            | InputAction::InstanceWidth
            | InputAction::InstanceHeight) => {
                let lang = self.lang();
                let id = self
                    .config_target
                    .clone()
                    .ok_or_else(|| lang.pick("No instance selected", "未选择实例").to_owned())?;
                let manager = InstanceManager::new(&self.game_dir);
                let mut marker = manager.read_config(&id);
                let raw = value.trim();
                let text = (!raw.is_empty()).then(|| raw.to_owned());
                match field {
                    InputAction::InstanceJava => {
                        marker.java = text
                            .as_deref()
                            .map(crate::java::executable_path)
                            .transpose()
                            .map_err(|e| e.to_string())?;
                    }
                    InputAction::InstanceJvm => {
                        crate::split_args(raw)?;
                        marker.jvm_args = text;
                    }
                    InputAction::InstanceGc => {
                        if !raw.is_empty() {
                            crate::launcher::GcPreset::parse(raw)?;
                        }
                        marker.gc = text.filter(|v| !v.eq_ignore_ascii_case("auto"));
                    }
                    InputAction::InstanceWidth | InputAction::InstanceHeight => {
                        let n = text
                            .map(|v| {
                                v.parse::<std::num::NonZeroU32>()
                                    .map(|n| n.get())
                                    .map_err(|_| {
                                        lang.pick(
                                            "Enter a positive pixel count",
                                            "请输入正整数像素值",
                                        )
                                        .to_owned()
                                    })
                            })
                            .transpose()?;
                        if field == InputAction::InstanceWidth {
                            marker.width = n;
                        } else {
                            marker.height = n;
                        }
                    }
                    _ => unreachable!(),
                }
                manager
                    .write_config(&id, &marker)
                    .map_err(|e| e.to_string())?;
                self.refresh_local();
                self.log_and_toast(
                    LogLevel::Ok,
                    format!(
                        "{} · {id}",
                        lang.pick("Instance settings saved", "已保存实例设置")
                    ),
                );
                Ok(())
            }
            InputAction::InstanceRam => {
                let lang = self.lang();
                let id = self
                    .config_target
                    .clone()
                    .or_else(|| self.settings.active_version.clone())
                    .ok_or_else(|| lang.pick("No instance selected", "未选择实例").to_string())?;
                let raw = value.trim();
                let ram = if raw.is_empty() || raw.eq_ignore_ascii_case("global") {
                    None
                } else {
                    Some(crate::parse_ram(raw).map_err(|e| e.to_string())?)
                };
                let manager = InstanceManager::new(&self.game_dir);
                let mut marker = manager.read_config(&id);
                marker.ram_mb = ram;
                manager
                    .write_config(&id, &marker)
                    .map_err(|e| e.to_string())?;
                self.refresh_local();
                let message = match ram {
                    Some(mb) if lang == Lang::Chinese => format!("实例 {id} 内存覆盖为 {mb} MiB"),
                    Some(mb) => format!("Instance {id} RAM override: {mb} MiB"),
                    None if lang == Lang::Chinese => format!("实例 {id} 已恢复使用全局内存"),
                    None => format!("Instance {id} RAM reset to global"),
                };
                self.log_and_toast(LogLevel::Ok, message);
                Ok(())
            }
            InputAction::InstanceServer => {
                let lang = self.lang();
                let id = self
                    .config_target
                    .clone()
                    .or_else(|| self.settings.active_version.clone())
                    .ok_or_else(|| lang.pick("No instance selected", "未选择实例").to_string())?;
                let raw = value.trim();
                let server = if raw.is_empty() {
                    None
                } else {
                    crate::launcher::parse_server(raw).map_err(|e| e.to_string())?;
                    Some(raw.to_string())
                };
                let manager = InstanceManager::new(&self.game_dir);
                let mut marker = manager.read_config(&id);
                marker.server = server.clone();
                manager
                    .write_config(&id, &marker)
                    .map_err(|e| e.to_string())?;
                self.refresh_local();
                let message = match server {
                    Some(host) if lang == Lang::Chinese => {
                        format!("实例 {id} 自动连接服务器：{host}")
                    }
                    Some(host) => format!("Instance {id} auto-join server: {host}"),
                    None if lang == Lang::Chinese => format!("实例 {id} 已清除默认服务器"),
                    None => format!("Instance {id} server cleared"),
                };
                self.log_and_toast(LogLevel::Ok, message);
                Ok(())
            }
            InputAction::InstanceNotes => {
                let lang = self.lang();
                let id = self
                    .config_target
                    .clone()
                    .or_else(|| self.settings.active_version.clone())
                    .ok_or_else(|| lang.pick("No instance selected", "未选择实例").to_string())?;
                let raw = value.trim();
                let notes = if raw.is_empty() {
                    None
                } else {
                    Some(raw.to_string())
                };
                let manager = InstanceManager::new(&self.game_dir);
                let mut marker = manager.read_config(&id);
                marker.notes = notes;
                manager
                    .write_config(&id, &marker)
                    .map_err(|e| e.to_string())?;
                self.refresh_local();
                self.log_and_toast(
                    LogLevel::Ok,
                    lang.pick("Instance notes saved", "实例备注已保存"),
                );
                Ok(())
            }
            InputAction::PingServer => {
                let raw = value.trim();
                crate::launcher::parse_server(raw).map_err(|e| e.to_string())?;
                self.server_ping_loading = true;
                self.screen = Screen::Tools;
                self.tools_cursor = 8;
                let lang = self.lang();
                self.add_log(
                    LogLevel::Info,
                    if lang == Lang::Chinese {
                        format!("正在检测服务器 {raw}…")
                    } else {
                        format!("Pinging server {raw}…")
                    },
                );
                jobs::start_single_ping(self.tx.clone(), raw.to_string());
                Ok(())
            }
            InputAction::AddServerBookmark => {
                let lang = self.lang();
                let raw = value.trim();
                let (name, address) = if let Some((left, right)) = raw.split_once('=') {
                    (Some(left.trim()), right.trim())
                } else {
                    (None, raw)
                };
                let saved = crate::servers::add_bookmark(&self.game_dir, address, name)
                    .map_err(|e| e.to_string())?;
                self.log_and_toast(
                    LogLevel::Ok,
                    if lang == Lang::Chinese {
                        format!("已保存服务器书签：{} ({})", saved.name, saved.address)
                    } else {
                        format!("Saved server bookmark: {} ({})", saved.name, saved.address)
                    },
                );
                self.begin_server_pings();
                Ok(())
            }
            InputAction::GameOptionValue => {
                let lang = self.lang();
                let id = self
                    .option_target_version
                    .clone()
                    .or_else(|| self.settings.active_version.clone())
                    .ok_or_else(|| lang.pick("No instance selected", "未选择实例").to_string())?;
                let key = self
                    .option_target_key
                    .clone()
                    .ok_or_else(|| lang.pick("No option selected", "未选择选项").to_string())?;
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    return Err(lang
                        .pick("Option value cannot be empty", "选项值不能为空")
                        .to_string());
                }
                let manager = crate::content::ContentManager::new(&self.game_dir);
                manager
                    .set_game_options(&id, &[(key.clone(), trimmed.to_string())])
                    .map_err(|e| e.to_string())?;
                self.log_and_toast(
                    LogLevel::Ok,
                    if lang == Lang::Chinese {
                        format!("已更新 {id} options.txt：{key}={trimmed}")
                    } else {
                        format!("Updated {id} options.txt: {key}={trimmed}")
                    },
                );
                Ok(())
            }
        }
    }

    fn apply_pick(&mut self, kind: PickerKind, id: &str) -> AppCommand {
        match kind {
            PickerKind::RemoteVersions => {
                let installed = self.versions.iter().any(|row| row.id == id);
                let lang = self.lang();
                self.modal = Some(Modal::Confirm {
                    title: format!("Minecraft {id}"),
                    lines: vec![
                        if installed {
                            lang.pick(
                                "This version is already installed; missing files will be verified.",
                                "该版本已安装，将校验缺失文件。",
                            )
                        } else {
                            lang.pick(
                                "Download the client, libraries and assets now?",
                                "现在下载客户端、库和资源文件？",
                            )
                        }
                        .into(),
                        lang.pick(
                            "Progress is shown below the screen while it runs.",
                            "运行进度会显示在界面底部。",
                        )
                        .into(),
                    ],
                    action: ConfirmAction::DownloadVersion(id.to_string()),
                    danger: false,
                });
            }
            PickerKind::Loaders => {
                if id == "auto" {
                    self.settings.active_loader = None;
                    self.settings_autosave_blocked = false;
                    self.save_settings_silent();
                    self.log_and_toast(
                        LogLevel::Info,
                        self.lang().pick("Launch loader: Auto", "启动加载器：自动"),
                    );
                } else if self.loader_installed(id) {
                    self.settings.active_loader = Some(id.to_string());
                    self.settings_autosave_blocked = false;
                    self.save_settings_silent();
                    self.log_and_toast(
                        LogLevel::Info,
                        if self.lang() == Lang::Chinese {
                            format!("启动加载器：{}", loader_label(id))
                        } else {
                            format!("Launch loader: {}", loader_label(id))
                        },
                    );
                } else {
                    let label = loader_label(id);
                    let lang = self.lang();
                    self.modal = Some(Modal::Confirm {
                        title: if lang == Lang::Chinese {
                            format!("安装 {label}")
                        } else {
                            format!("Install {label}")
                        },
                        lines: vec![
                            if lang == Lang::Chinese {
                                format!("为当前版本运行 {label} 安装器？")
                            } else {
                                format!("Run the {label} installer for the active version?")
                            },
                            lang.pick(
                                "Forge-family installers run third-party code; use trusted builds.",
                                "Forge 系列安装器会运行第三方代码，请只使用可信构建。",
                            )
                            .into(),
                        ],
                        action: ConfirmAction::InstallLoader(id.to_string()),
                        danger: false,
                    });
                }
            }
            PickerKind::InstalledVersions => {
                self.set_active_version(id.to_string());
            }
            PickerKind::JavaRuntimes => {
                let lang = self.lang();
                if id == "__browse__" {
                    self.open_java_input();
                    return AppCommand::None;
                }
                if id == "__auto__" {
                    self.settings.java.clear();
                    self.settings_autosave_blocked = false;
                    self.save_settings_silent();
                    self.log_and_toast(
                        LogLevel::Info,
                        lang.pick("Java will be auto-detected", "Java 将自动检测"),
                    );
                    return AppCommand::None;
                }
                match resolve_java_setting(id, lang) {
                    Ok((resolved, major)) => {
                        self.settings.java = resolved.clone();
                        self.settings_autosave_blocked = false;
                        self.save_settings_silent();
                        let message = match major {
                            Some(major) if lang == Lang::Chinese => {
                                format!("已选择 Java {major}：{resolved}")
                            }
                            Some(major) => format!("Java {major} selected: {resolved}"),
                            None => format!("Java path set to {resolved}"),
                        };
                        self.log_and_toast(LogLevel::Ok, message);
                    }
                    Err(error) => self.log_and_toast(LogLevel::Error, error),
                }
            }
            PickerKind::InstanceConfig => {
                let lang = self.lang();
                let Some(target) = self
                    .config_target
                    .clone()
                    .or_else(|| self.instance_target().map(|v| v.id.clone()))
                else {
                    return AppCommand::None;
                };
                let manager = InstanceManager::new(&self.game_dir);
                let mut marker = manager.read_config(&target);
                match id {
                    "ram" => {
                        let initial = marker.ram_mb.map(|mb| format!("{mb}M")).unwrap_or_default();
                        self.modal = Some(Modal::Input {
                            title: if lang == Lang::Chinese {
                                format!("实例内存覆盖 · {target}")
                            } else {
                                format!("Instance RAM override · {target}")
                            },
                            hint: lang
                                .pick(
                                    "e.g. 6G or 6144M; leave empty to use global RAM",
                                    "例如 6G 或 6144M；留空则使用全局内存",
                                )
                                .into(),
                            input: TextInput::new(initial).with_max_chars(32),
                            action: InputAction::InstanceRam,
                            error: None,
                        });
                    }
                    "server" => {
                        self.modal = Some(Modal::Input {
                            title: if lang == Lang::Chinese {
                                format!("默认自动连接服务器 · {target}")
                            } else {
                                format!("Auto-join server · {target}")
                            },
                            hint: lang
                                .pick(
                                    "host or host:port (leave empty to disable)",
                                    "服务器地址 host 或 host:port（留空禁用）",
                                )
                                .into(),
                            input: TextInput::new(marker.server.unwrap_or_default())
                                .with_max_chars(128),
                            action: InputAction::InstanceServer,
                            error: None,
                        });
                    }
                    "fullscreen" => {
                        marker.fullscreen = match marker.fullscreen {
                            None => Some(true),
                            Some(true) => Some(false),
                            Some(false) => None,
                        };
                        if let Err(error) = manager.write_config(&target, &marker) {
                            self.log_and_toast(LogLevel::Error, error.to_string());
                        } else {
                            self.refresh_local();
                            let state = match marker.fullscreen {
                                Some(true) => lang.pick("On", "开启"),
                                Some(false) => lang.pick("Off", "关闭"),
                                None => lang.pick("Global", "跟随全局"),
                            };
                            self.log_and_toast(
                                LogLevel::Ok,
                                if lang == Lang::Chinese {
                                    format!("实例 {target} 全屏覆盖：{state}")
                                } else {
                                    format!("Instance {target} fullscreen: {state}")
                                },
                            );
                        }
                    }
                    "notes" => {
                        self.modal = Some(Modal::Input {
                            title: if lang == Lang::Chinese {
                                format!("实例备注 · {target}")
                            } else {
                                format!("Instance notes · {target}")
                            },
                            hint: lang
                                .pick(
                                    "Short memo shown on instance details (empty clears)",
                                    "显示在实例详情中的简短备注（留空清除）",
                                )
                                .into(),
                            input: TextInput::new(marker.notes.unwrap_or_default())
                                .with_max_chars(200),
                            action: InputAction::InstanceNotes,
                            error: None,
                        });
                    }
                    "reset" => {
                        let prompt = lang.pick("Reset instance settings?", "重置实例独立设置？");
                        let detail = lang.pick(
                            "Restore global launch settings. Keep notes, stats and game options.",
                            "恢复全局启动设置。保留备注、游玩统计和游戏选项。",
                        );
                        self.modal = Some(Modal::Confirm {
                            title: format!("{prompt} · {target}"),
                            lines: vec![detail.into()],
                            action: ConfirmAction::ResetInstance(target),
                            danger: true,
                        });
                    }
                    key => {
                        if let Some(f) = instance_fields(&marker, lang)
                            .into_iter()
                            .find(|f| f.key == key)
                        {
                            self.modal = Some(Modal::Input {
                                title: format!("{} · {target}", f.label),
                                hint: format!(
                                    "{} · {}",
                                    f.hint,
                                    lang.pick("Empty inherits global", "留空跟随全局")
                                ),
                                input: TextInput::new(f.value.unwrap_or_default())
                                    .with_max_chars(4096),
                                action: f.action,
                                error: None,
                            });
                        }
                    }
                }
            }
            PickerKind::GameOptions => {
                let lang = self.lang();
                let Some(target) = self
                    .option_target_version
                    .clone()
                    .or_else(|| self.instance_target().map(|v| v.id.clone()))
                    .or_else(|| self.settings.active_version.clone())
                else {
                    return AppCommand::None;
                };
                let manager = crate::content::ContentManager::new(&self.game_dir);
                if let Some(preset) = id.strip_prefix("preset:") {
                    match manager.apply_options_preset(&target, preset) {
                        Ok(applied) => {
                            self.log_and_toast(
                                LogLevel::Ok,
                                if lang == Lang::Chinese {
                                    format!(
                                        "已对 {target} 应用预设「{preset}」（写入 {} 项）",
                                        applied.len()
                                    )
                                } else {
                                    format!(
                                        "Applied '{preset}' preset to {target} ({} keys updated)",
                                        applied.len()
                                    )
                                },
                            );
                        }
                        Err(error) => self.log_and_toast(LogLevel::Error, error.to_string()),
                    }
                } else if let Some(key) = id.strip_prefix("toggle:") {
                    let current = manager
                        .read_game_options(&target)
                        .ok()
                        .and_then(|map| map.get(key).cloned())
                        .unwrap_or_else(|| "false".into());
                    let next = if current.eq_ignore_ascii_case("true") {
                        "false"
                    } else {
                        "true"
                    };
                    match manager.set_game_options(&target, &[(key.to_string(), next.to_string())])
                    {
                        Ok(_) => {
                            self.log_and_toast(
                                LogLevel::Ok,
                                if lang == Lang::Chinese {
                                    format!("{target} options.txt：{key}={next}")
                                } else {
                                    format!("{target} options.txt: {key}={next}")
                                },
                            );
                        }
                        Err(error) => self.log_and_toast(LogLevel::Error, error.to_string()),
                    }
                } else if let Some(key) = id.strip_prefix("edit:") {
                    let current = manager
                        .read_game_options(&target)
                        .ok()
                        .and_then(|map| map.get(key).cloned())
                        .unwrap_or_default();
                    self.option_target_version = Some(target.clone());
                    self.option_target_key = Some(key.to_string());
                    self.modal = Some(Modal::Input {
                        title: if lang == Lang::Chinese {
                            format!("修改 options.txt · {key} ({target})")
                        } else {
                            format!("Edit options.txt · {key} ({target})")
                        },
                        hint: lang
                            .pick(
                                "Enter new value for options.txt · esc cancel",
                                "输入 options.txt 的新值 · esc 取消",
                            )
                            .into(),
                        input: TextInput::new(current).with_max_chars(128),
                        action: InputAction::GameOptionValue,
                        error: None,
                    });
                }
            }
        }
        AppCommand::None
    }

    // ── actions ───────────────────────────────────────────────────

    pub fn cancel_job(&mut self) {
        let Some(job) = self.job.as_mut() else {
            return;
        };
        if job.is_running() {
            if job.cancel_requested {
                return;
            }
            job.cancel_requested = true;
            progress::request_cancel();
            self.add_log(
                LogLevel::Warn,
                self.lang().pick("Cancellation requested", "已请求取消任务"),
            );
            self.toast(LogLevel::Warn, self.lang().pick("Cancelling…", "正在取消…"));
        } else {
            self.job = None;
        }
    }

    pub fn request_quit(&mut self) {
        if self.job.as_ref().is_some_and(|job| job.is_running()) {
            let lang = self.lang();
            self.modal = Some(Modal::Confirm {
                title: lang.pick("Quit while busy?", "任务进行中，退出？").into(),
                lines: vec![
                    lang.pick(
                        "A background task is still running.",
                        "仍有后台任务正在运行。",
                    )
                    .into(),
                    lang.pick(
                        "It will be cancelled when the launcher exits.",
                        "退出启动器时会取消该任务。",
                    )
                    .into(),
                ],
                action: ConfirmAction::Quit,
                danger: true,
            });
        } else {
            self.quit = true;
        }
    }

    fn open_offline_input(&mut self) {
        let lang = self.lang();
        self.modal = Some(Modal::Input {
            title: lang.pick("Add offline account", "添加离线账号").into(),
            hint: lang
                .pick(
                    "1–16 A-Z, a-z, 0-9, _ · sets default",
                    "1–16 位字母、数字或下划线 · 设为默认",
                )
                .into(),
            input: TextInput::new("").with_max_chars(16),
            action: InputAction::OfflineName,
            error: None,
        });
    }

    fn open_java_picker(&mut self) {
        let lang = self.lang();
        let current = self.settings.java.clone();
        let mut items = Vec::new();
        items.push(PickerItem {
            id: "__auto__".into(),
            label: lang.pick("Auto-detect", "自动检测").to_string(),
            meta: lang
                .pick(
                    "pick the best installed runtime",
                    "自动选择本机最合适的运行时",
                )
                .to_string(),
            tag: "auto".into(),
            installed: current.trim().is_empty(),
        });
        let required = self.current_version().and_then(|row| row.java_major);
        let infos = crate::java::detect_java(Some(&self.game_dir));
        let recommended = crate::java::best_java(&infos, required).map(|info| info.path.clone());
        for info in infos {
            let installed = !current.trim().is_empty() && info.path == current;
            let tag = if recommended.as_deref() == Some(info.path.as_str()) {
                lang.pick("recommended", "推荐").to_string()
            } else {
                info.origin.label().to_string()
            };
            items.push(PickerItem {
                id: info.path.clone(),
                label: info.label(),
                meta: info.meta(),
                tag,
                installed,
            });
        }
        items.push(PickerItem {
            id: "__browse__".into(),
            label: lang
                .pick("Enter a path manually", "手动输入路径")
                .to_string(),
            meta: lang
                .pick(
                    "java executable or JDK folder",
                    "Java 可执行文件或 JDK 目录",
                )
                .to_string(),
            tag: "input".into(),
            installed: false,
        });
        self.modal = Some(Modal::Picker(PickerState::new(
            lang.pick("Java runtime", "Java 运行时").to_string(),
            lang.pick(
                "enter select · type to filter · esc close",
                "回车选择 · 输入筛选 · esc 关闭",
            )
            .to_string(),
            PickerKind::JavaRuntimes,
            items,
        )));
    }

    fn open_jvm_input(&mut self) {
        let lang = self.lang();
        self.modal = Some(Modal::Input {
            title: lang.pick("JVM arguments", "JVM 参数").to_string(),
            hint: lang
                .pick(
                    "Extra JVM flags, e.g. -Dfoo=bar -XX:+UseStringDeduplication",
                    "附加 JVM 参数，例如 -Dfoo=bar -XX:+UseStringDeduplication",
                )
                .to_string(),
            input: TextInput::new(self.settings.jvm_args.clone()).with_max_chars(1024),
            action: InputAction::JvmArgs,
            error: None,
        });
    }

    fn open_java_input(&mut self) {
        let lang = self.lang();
        self.modal = Some(Modal::Input {
            title: lang.pick("Java executable", "Java 路径").into(),
            hint: lang
                .pick(
                    "Path to java or a JDK/JRE folder; empty auto-detects",
                    "Java 可执行文件或 JDK/JRE 目录；留空则自动检测",
                )
                .into(),
            input: TextInput::new(self.settings.java.clone()).with_max_chars(512),
            action: InputAction::JavaPath,
            error: None,
        });
    }

    fn set_selected_default(&mut self) {
        let Some(account) = self.selected_account() else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick("No account selected", "未选择账号"),
            );
            return;
        };
        let key = account.key.clone();
        match AccountManager::set_default_metadata(&self.game_dir, &key) {
            Ok(()) => {
                self.refresh_accounts();
                let lang = self.lang();
                let message = if lang == Lang::Chinese {
                    format!("默认账号已切换为 {key}")
                } else {
                    format!("Default account switched to {key}")
                };
                self.log_and_toast(LogLevel::Ok, message);
            }
            Err(error) => {
                let prefix = self.lang().pick("Switch account", "切换账号");
                self.log_and_toast(LogLevel::Error, format!("{prefix}: {error}"));
            }
        }
    }

    pub fn set_active_version(&mut self, version: String) {
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        if !self.versions.iter().any(|row| row.id == version) {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("That version is not installed", "该版本尚未安装"),
            );
            return;
        }
        if let Err(error) = crate::selection::save(&self.game_dir, Some(&version)) {
            self.log_and_toast(LogLevel::Error, error);
            return;
        }
        if self.settings.active_version.as_ref() != Some(&version) {
            self.settings.active_loader = None;
        }
        self.selection_required = false;
        self.settings.active_version = Some(version.clone());
        if !self.versions_filter.value().is_empty() {
            self.versions_filter.clear();
        }
        if let Some(index) = self.versions.iter().position(|row| row.id == version) {
            self.version_sel = index;
            self.version_state.select(Some(index));
        }
        self.refresh_mods();
        self.refresh_content();
        let lang = self.lang();
        let message = if lang == Lang::Chinese {
            format!("活跃版本：{version}")
        } else {
            format!("Active version: {version}")
        };
        self.log_and_toast(LogLevel::Info, message);
    }

    fn play_active(&mut self) -> AppCommand {
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.show_job_panel = true;
            self.toast(
                LogLevel::Info,
                self.lang().pick(
                    "Busy · wait for the task to finish",
                    "任务进行中 · 完成后再启动",
                ),
            );
            return AppCommand::None;
        }
        if self.versions.is_empty() {
            self.open_remote_picker();
            return AppCommand::None;
        }
        if self.current_version().is_none() {
            self.screen = Screen::Versions;
            self.toast(
                LogLevel::Info,
                self.lang()
                    .pick("Select an instance with v", "选中实例后按 v 设为当前"),
            );
            return AppCommand::None;
        }
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick("No active version", "没有活跃版本"),
            );
            return AppCommand::None;
        };
        self.launch_version(version)
    }

    fn launch_version(&mut self, version: String) -> AppCommand {
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return AppCommand::None;
        }
        if self.settings.active_version.as_ref() != Some(&version) {
            self.set_active_version(version.clone());
            if self.settings.active_version.as_ref() != Some(&version) {
                return AppCommand::None;
            }
        }
        let Some(account) = self.account_for(Some(&version)) else {
            self.screen = Screen::Accounts;
            // The empty-state choices are already actionable; a toast would
            // obscure the last choice at the minimum terminal height.
            if !self.accounts.is_empty() {
                self.toast(
                    LogLevel::Warn,
                    self.lang().pick(
                        "No profile for this instance · m / a / y",
                        "此实例尚无账号 · m 微软 / a 离线 / y 外置",
                    ),
                );
            }
            return AppCommand::None;
        };
        if account.needs_microsoft_refresh() && !Client::load(&self.game_dir).valid() {
            self.open_client_setup();
            return AppCommand::None;
        }
        AppCommand::Suspend(SuspendTask::Launch)
    }

    pub fn begin_download(&mut self, version: String) {
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = Some(version.clone());
        self.pending_loader = None;
        self.show_job_panel = true;
        let lang = self.lang();
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("下载 Minecraft {version}")
            } else {
                format!("Download Minecraft {version}")
            },
        ));
        if let Some(job) = self.job.as_mut() {
            job.retry_version = Some(version.clone());
        }
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_download(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            version,
            self.settings.threads,
            false,
        );
    }

    pub fn begin_loader_install(&mut self, loader: String) {
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        };
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = Some(loader.clone());
        self.show_job_panel = true;
        let label = match loader.as_str() {
            "fabric" => "Fabric",
            "quilt" => "Quilt",
            "forge" => "Forge",
            "neoforge" => "NeoForge",
            other => other,
        };
        let lang = self.lang();
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("为 {version} 安装 {label}")
            } else {
                format!("Install {label} for {version}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        if loader == "fabric" {
            jobs::start_fabric(self.tx.clone(), id, self.game_dir.clone(), version, None);
        } else if loader == "quilt" {
            jobs::start_quilt(self.tx.clone(), id, self.game_dir.clone(), version, None);
        } else {
            jobs::start_loader_install(
                self.tx.clone(),
                id,
                self.game_dir.clone(),
                self.settings.clone(),
                loader,
                version,
            );
        }
    }

    fn begin_mod_install(
        &mut self,
        slug: String,
        title: String,
        version_id: Option<String>,
        loader_override: Option<String>,
    ) {
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        };
        let effective_loader = loader_override.or_else(|| self.active_loader_id());
        if self.active_loader().is_none() && effective_loader.is_none() {
            self.toast(
                LogLevel::Warn,
                self.lang().pick(
                    "Install Fabric, Forge or NeoForge before adding mods",
                    "请先安装 Fabric、Forge 或 NeoForge 再添加模组",
                ),
            );
            self.open_loader_picker();
            return;
        }
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.show_job_panel = true;
        let lang = self.lang();
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("安装 {title}")
            } else {
                format!("Install {title}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_mod_install(
            self.tx.clone(),
            id,
            jobs::ModInstallJob {
                game_dir: self.game_dir.clone(),
                settings: self.settings.clone(),
                slug,
                mc_version: version,
                loader: effective_loader,
                mod_version: version_id,
            },
        );
    }

    fn open_rename_input(&mut self) {
        let Some(version) = self.selected_version().map(|row| row.id.clone()) else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick("No version selected", "未选择版本"),
            );
            return;
        };
        let lang = self.lang();
        self.rename_source = Some(version.clone());
        self.modal = Some(Modal::Input {
            title: lang.pick("Rename instance", "重命名实例").to_string(),
            hint: lang
                .pick(
                    "New id for the version directory; no slashes",
                    "版本目录的新 ID；不能包含斜杠",
                )
                .to_string(),
            input: TextInput::new(version).with_max_chars(64),
            action: InputAction::RenameVersion,
            error: None,
        });
    }

    fn open_copy_input(&mut self) {
        let Some(version) = self.selected_version().map(|row| row.id.clone()) else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick("No version selected", "未选择版本"),
            );
            return;
        };
        let lang = self.lang();
        self.copy_source = Some(version.clone());
        self.modal = Some(Modal::Input {
            title: lang.pick("Copy instance", "复制实例").to_string(),
            hint: lang
                .pick(
                    "New id for the copy (saves and mods are included)",
                    "副本的新 ID（包含存档和模组）",
                )
                .to_string(),
            input: TextInput::new(format!("{version}-copy")).with_max_chars(64),
            action: InputAction::CopyVersion,
            error: None,
        });
    }

    fn open_export_input(&mut self) {
        let Some(version) = self.selected_version().map(|row| row.id.clone()) else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick("No version selected", "未选择版本"),
            );
            return;
        };
        let lang = self.lang();
        let default_path = self
            .game_dir
            .join("modpacks")
            .join(format!(
                "{}.mrpack",
                crate::instance::sanitize_instance_id(&version)
            ))
            .display()
            .to_string();
        self.export_source = Some(version);
        self.modal = Some(Modal::Input {
            title: lang.pick("Export modpack", "导出整合包").to_string(),
            hint: lang
                .pick(
                    "Destination .mrpack path (relative paths use the game dir)",
                    "导出的 .mrpack 路径（相对路径基于游戏目录）",
                )
                .to_string(),
            input: TextInput::new(default_path).with_max_chars(512),
            action: InputAction::ExportModpack,
            error: None,
        });
    }

    pub fn open_import_modpack_input(&mut self) {
        let lang = self.lang();
        self.modal = Some(Modal::Input {
            title: lang
                .pick(
                    "Import Modpack (.mrpack / .zip)",
                    "导入整合包（.mrpack / 传统 .zip）",
                )
                .into(),
            hint: lang
                .pick(
                    "Modrinth, CurseForge, MCBBS, MultiMC/Prism, HMCL .zip — or drag file here",
                    "支持 Modrinth / CurseForge / MCBBS / MultiMC / HMCL .zip，可直接拖放文件到终端",
                )
                .into(),
            input: TextInput::new("").with_max_chars(1024),
            action: InputAction::ImportModpack,
            error: None,
        });
    }

    pub fn open_import_asset_input(&mut self) {
        let lang = self.lang();
        self.modal = Some(Modal::Input {
            title: lang
                .pick("Import Local Asset", "导入本地资产")
                .into(),
            hint: lang
                .pick(
                    "Path(s) to modpack .zip/.mrpack, .jar mod, world, resource/shader pack — or drag here",
                    "输入或拖放整合包 .zip/.mrpack、模组 .jar、存档、资源包、光影包或数据包路径",
                )
                .into(),
            input: TextInput::new("").with_max_chars(2048),
            action: InputAction::ImportAsset,
            error: None,
        });
    }

    fn confirm_drop_import(&mut self, state: DropImportState) {
        let lang = self.lang();
        let supported: Vec<std::path::PathBuf> = state
            .assets
            .iter()
            .filter(|a| a.kind.is_supported())
            .map(|a| a.path.clone())
            .collect();
        if supported.is_empty() {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "No supported Minecraft assets to import",
                    "没有可导入的 Minecraft 资产",
                ),
            );
            return;
        }
        if state.needs_instance() && state.target_instance.is_none() {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Select or install an instance first before importing mods/packs/saves",
                    "导入模组/资源包/存档前请先安装或选择一个活跃实例",
                ),
            );
            return;
        }
        self.begin_drop_import(
            supported,
            state.target_instance,
            state.install_loader,
            state.enable_packs,
        );
    }

    fn begin_drop_import(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        target_instance: Option<String>,
        install_loader: bool,
        enable_packs: bool,
    ) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let title = if paths.len() == 1 {
            let label = paths[0]
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "asset".into());
            if lang == Lang::Chinese {
                format!("导入 {label}")
            } else {
                format!("Import {label}")
            }
        } else if lang == Lang::Chinese {
            format!("批量导入 {} 个资产", paths.len())
        } else {
            format!("Import {} asset(s)", paths.len())
        };
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.show_job_panel = true;
        self.job = Some(JobView::new(id, title));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_drop_import(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            self.settings.clone(),
            paths,
            target_instance,
            install_loader,
            enable_packs,
        );
    }

    fn instance_target(&self) -> Option<&VersionRow> {
        if self.screen == Screen::Versions {
            self.selected_version()
        } else {
            self.current_version()
        }
    }

    pub fn confirm_backup_instance(&mut self) {
        let lang = self.lang();
        let Some(version) = self.instance_target().map(|row| row.id.clone()) else {
            self.toast(
                LogLevel::Warn,
                lang.pick("No instance selected", "未选择实例"),
            );
            return;
        };
        self.modal = Some(Modal::Confirm {
            title: if lang == Lang::Chinese {
                format!("备份实例 {version}")
            } else {
                format!("Backup instance {version}")
            },
            lines: vec![
                lang.pick(
                    "Creates a timestamped zip of saves, config and options under backups/.",
                    "将在 backups/ 下创建包含存档、配置与选项的时间戳压缩包。",
                )
                .into(),
                lang.pick(
                    "Mods are excluded to keep archives lean (use CLI --with-mods to include).",
                    "默认不包含模组文件以减小体积（如需包含可用 CLI --with-mods）。",
                )
                .into(),
            ],
            action: ConfirmAction::BackupInstance(version),
            danger: false,
        });
    }

    pub fn open_instance_config_picker(&mut self) {
        let lang = self.lang();
        let Some(version) = self.instance_target().map(|row| row.id.clone()) else {
            self.toast(
                LogLevel::Warn,
                lang.pick("No instance selected", "未选择实例"),
            );
            return;
        };
        self.config_target = Some(version.clone());
        let marker = InstanceManager::new(&self.game_dir).read_config(&version);
        let ram_meta = marker
            .ram_mb
            .map(|mb| format!("{mb} MiB"))
            .unwrap_or_else(|| lang.pick("global default", "跟随全局").into());
        let server_meta = marker
            .server
            .clone()
            .unwrap_or_else(|| lang.pick("none", "无").into());
        let fs_meta = match marker.fullscreen {
            Some(true) => lang.pick("On", "开启"),
            Some(false) => lang.pick("Off", "关闭"),
            None => lang.pick("global default", "跟随全局"),
        };
        let notes_meta = marker
            .notes
            .clone()
            .unwrap_or_else(|| lang.pick("none", "无").into());
        let mut items = vec![
            PickerItem {
                id: "ram".into(),
                label: lang
                    .pick("RAM override (-Xmx)", "独立内存覆盖 (-Xmx)")
                    .into(),
                meta: ram_meta,
                tag: if marker.ram_mb.is_some() {
                    "custom".into()
                } else {
                    String::new()
                },
                installed: marker.ram_mb.is_some(),
            },
            PickerItem {
                id: "server".into(),
                label: lang.pick("Auto-join server", "启动自动进服").into(),
                meta: server_meta,
                tag: if marker.server.is_some() {
                    "custom".into()
                } else {
                    String::new()
                },
                installed: marker.server.is_some(),
            },
            PickerItem {
                id: "fullscreen".into(),
                label: lang.pick("Fullscreen override", "全屏覆盖").into(),
                meta: fs_meta.into(),
                tag: if marker.fullscreen.is_some() {
                    "custom".into()
                } else {
                    String::new()
                },
                installed: marker.fullscreen.is_some(),
            },
            PickerItem {
                id: "notes".into(),
                label: lang.pick("Instance notes", "实例备注").into(),
                meta: notes_meta,
                tag: String::new(),
                installed: marker.notes.is_some(),
            },
            PickerItem {
                id: "reset".into(),
                label: lang
                    .pick("Reset all overrides to global", "清除所有覆盖（恢复全局）")
                    .into(),
                meta: lang
                    .pick("keeps playtime and launch count", "保留游玩时长和启动次数")
                    .into(),
                tag: String::new(),
                installed: false,
            },
        ];
        for f in instance_fields(&marker, lang) {
            let custom = f.value.is_some();
            items.insert(
                items.len() - 1,
                PickerItem {
                    id: f.key.into(),
                    label: f.label.into(),
                    meta: f
                        .value
                        .unwrap_or_else(|| lang.pick("global default", "跟随全局").into()),
                    tag: if custom {
                        "custom".into()
                    } else {
                        String::new()
                    },
                    installed: custom,
                },
            );
        }
        self.modal = Some(Modal::Picker(PickerState::new(
            if lang == Lang::Chinese {
                format!("实例独立配置 · {version}")
            } else {
                format!("Instance Config · {version}")
            },
            lang.pick(
                "enter edit override · saved to instance.json · esc close",
                "回车编辑覆盖 · 保存到 instance.json · esc 关闭",
            ),
            PickerKind::InstanceConfig,
            items,
        )));
    }

    // ── tools & maintenance actions ──────────────────────────────

    pub fn begin_doctor(&mut self) {
        if self.doctor_loading {
            return;
        }
        self.doctor_loading = true;
        self.add_log(
            LogLevel::Info,
            self.lang()
                .pick("Running environment diagnostics…", "正在运行环境诊断…"),
        );
        jobs::start_doctor(self.tx.clone(), self.game_dir.clone());
    }

    pub fn begin_speedtest(&mut self) {
        if self.speedtest_loading {
            return;
        }
        self.speedtest_loading = true;
        self.add_log(
            LogLevel::Info,
            self.lang().pick(
                "Benchmarking Mojang Official vs BMCLAPI…",
                "正在测试 Mojang 官方与 BMCLAPI 镜像速度…",
            ),
        );
        jobs::start_speedtest(self.tx.clone());
    }

    pub fn apply_speedtest_recommended(&mut self) {
        let Some(rec) = self.speedtest_recommended.clone() else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick("Run speedtest first", "请先运行镜像测速"),
            );
            return;
        };
        self.settings.source = rec.clone();
        self.settings.normalize();
        http::set_source_mode(self.settings.source_mode());
        self.settings_autosave_blocked = false;
        self.save_settings_silent();
        let lang = self.lang();
        self.log_and_toast(
            LogLevel::Ok,
            if lang == Lang::Chinese {
                format!("已应用推荐下载源：{rec}")
            } else {
                format!("Applied recommended download source: {rec}")
            },
        );
    }

    pub fn begin_prune_preview(&mut self) {
        if self.prune_loading {
            return;
        }
        self.prune_loading = true;
        self.add_log(
            LogLevel::Info,
            self.lang().pick(
                "Scanning unused libraries and assets…",
                "正在扫描未使用的库和资源缓存…",
            ),
        );
        jobs::start_prune_preview(self.tx.clone(), self.game_dir.clone());
    }

    pub fn confirm_apply_prune(&mut self) {
        let lang = self.lang();
        let Some(plan) = self.prune_plan.as_ref() else {
            self.begin_prune_preview();
            return;
        };
        if !plan.unreadable.is_empty() {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Refusing prune: some instance JSON files are unreadable",
                    "无法清理：存在无法解析的实例 JSON",
                ),
            );
            return;
        }
        if plan.is_empty() {
            self.toast(
                LogLevel::Ok,
                lang.pick("Cache is already clean", "缓存已很干净，无需清理"),
            );
            return;
        }
        let files = plan.libraries.len() + plan.assets.len();
        let bytes = theme::format_bytes(plan.bytes);
        self.modal = Some(Modal::Confirm {
            title: lang.pick("Prune unused cache", "清理未使用缓存").into(),
            lines: vec![
                if lang == Lang::Chinese {
                    format!("删除 {files} 个未引用的缓存文件，预计释放 {bytes}？")
                } else {
                    format!("Delete {files} unreferenced cached file(s) to free {bytes}?")
                },
                lang.pick(
                    "Installed worlds, mods, configs and active version files are untouched.",
                    "已安装的存档、模组、配置和当前版本文件不会被触动。",
                )
                .into(),
            ],
            action: ConfirmAction::ApplyPrune,
            danger: true,
        });
    }

    fn begin_prune_apply(&mut self) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(plan) = self.prune_plan.take() else {
            return;
        };
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            lang.pick("Prune unused cache", "清理未使用缓存"),
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_prune_apply(self.tx.clone(), id, plan);
    }

    pub fn confirm_repair(&mut self, deep: bool) {
        let lang = self.lang();
        self.modal = Some(Modal::Confirm {
            title: if deep {
                lang.pick("Deep SHA-1 repair", "深度 SHA-1 校验修复")
            } else {
                lang.pick("Quick file repair", "快速修复缺失文件")
            }
            .into(),
            lines: vec![
                if deep {
                    lang.pick(
                        "Re-hash every installed jar, library and asset object and re-download any damaged files?",
                        "重新校验所有客户端、库与资源对象的 SHA-1 并重新下载损坏文件？",
                    )
                } else {
                    lang.pick(
                        "Check all installed instances and re-download any missing client jars, libraries or assets?",
                        "检查所有已安装实例并补全缺失的客户端、库和资源文件？",
                    )
                }
                .into(),
                lang.pick(
                    "Progress will stream in the download drawer below.",
                    "实时进度将显示在底部任务面板中。",
                )
                .into(),
            ],
            action: ConfirmAction::Repair { deep },
            danger: false,
        });
    }

    fn begin_repair(&mut self, deep: bool) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if deep {
                lang.pick("Deep repair (SHA-1)", "深度校验修复 (SHA-1)")
            } else {
                lang.pick("Quick repair", "快速修复缺失文件")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_repair(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            self.settings.clone(),
            deep,
        );
    }

    fn begin_import_modpack(&mut self, archive: std::path::PathBuf) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let label = archive
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "modpack.mrpack".into());
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("导入整合包 {label}")
            } else {
                format!("Import modpack {label}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_import_modpack(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            self.settings.clone(),
            archive,
        );
    }

    fn begin_backup_instance(&mut self, instance: String) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("备份实例 {instance}")
            } else {
                format!("Backup instance {instance}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_backup_instance(self.tx.clone(), id, self.game_dir.clone(), instance, false);
    }

    pub fn confirm_install_java(&mut self, major: u32) {
        let lang = self.lang();
        self.modal = Some(Modal::Confirm {
            title: if lang == Lang::Chinese {
                format!("安装 Java {major}")
            } else {
                format!("Install Java {major}")
            },
            lines: vec![
                if lang == Lang::Chinese {
                    format!("从 Mojang 运行时镜像下载 Java {major} 到本启动器目录？")
                } else {
                    format!("Download Mojang's Java {major} runtime into the launcher directory?")
                },
                lang.pick(
                    "Stored privately under <game_dir>/java without modifying system Java.",
                    "私有安装到 <游戏目录>/java，不影响系统自带 Java。",
                )
                .into(),
            ],
            action: ConfirmAction::InstallJava(major),
            danger: false,
        });
    }

    fn begin_install_java(&mut self, major: u32) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("下载安装 Java {major}")
            } else {
                format!("Install Java {major}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_install_java(
            self.tx.clone(),
            id,
            self.game_dir.clone(),
            major,
            self.settings.threads,
        );
    }

    pub fn run_crash_diagnose(&mut self) {
        let lang = self.lang();
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick("No active version selected", "未选择活跃版本"),
            );
            return;
        };
        match crate::diagnose::analyze_instance(&self.game_dir, &version) {
            Some(diagnosis) => {
                let count = diagnosis.findings.len();
                self.last_diagnosis = Some(diagnosis);
                self.log_and_toast(
                    if count == 0 {
                        LogLevel::Ok
                    } else {
                        LogLevel::Warn
                    },
                    if lang == Lang::Chinese {
                        format!("崩溃分析完成：发现 {count} 条线索")
                    } else {
                        format!("Crash analysis complete: {count} finding(s)")
                    },
                );
            }
            None => {
                self.last_diagnosis = None;
                self.toast(
                    LogLevel::Info,
                    lang.pick(
                        "No crash reports or logs found for the active instance",
                        "活跃实例暂无崩溃报告或日志文件",
                    ),
                );
            }
        }
    }

    pub fn open_game_options_picker(&mut self) {
        let lang = self.lang();
        let Some(version) = self.instance_target().map(|row| row.id.clone()) else {
            self.toast(
                LogLevel::Warn,
                lang.pick("No instance selected", "未选择实例"),
            );
            return;
        };
        self.option_target_version = Some(version.clone());
        let opts = crate::content::ContentManager::new(&self.game_dir)
            .read_game_options(&version)
            .unwrap_or_default();
        let val =
            |k: &str, default: &str| opts.get(k).cloned().unwrap_or_else(|| default.to_string());
        let items = vec![
            PickerItem {
                id: "preset:performance".into(),
                label: lang
                    .pick("Preset: Performance (high FPS)", "预设：性能优先（高帧率）")
                    .into(),
                meta: "renderDistance=8 · simulationDistance=6 · graphicsMode=0 · maxFps=260"
                    .into(),
                tag: "preset".into(),
                installed: false,
            },
            PickerItem {
                id: "preset:balanced".into(),
                label: lang
                    .pick("Preset: Balanced (default)", "预设：均衡默认")
                    .into(),
                meta: "renderDistance=12 · simulationDistance=10 · graphicsMode=1 · maxFps=120"
                    .into(),
                tag: "preset".into(),
                installed: false,
            },
            PickerItem {
                id: "preset:quality".into(),
                label: lang
                    .pick("Preset: Quality (visuals)", "预设：画质优先")
                    .into(),
                meta: "renderDistance=20 · simulationDistance=12 · graphicsMode=2 · particles=0"
                    .into(),
                tag: "preset".into(),
                installed: false,
            },
            PickerItem {
                id: "edit:renderDistance".into(),
                label: lang
                    .pick("Render distance (chunks)", "视距 (renderDistance)")
                    .into(),
                meta: val("renderDistance", "12"),
                tag: "edit".into(),
                installed: opts.contains_key("renderDistance"),
            },
            PickerItem {
                id: "edit:simulationDistance".into(),
                label: lang
                    .pick("Simulation distance", "模拟距离 (simulationDistance)")
                    .into(),
                meta: val("simulationDistance", "12"),
                tag: "edit".into(),
                installed: opts.contains_key("simulationDistance"),
            },
            PickerItem {
                id: "edit:maxFps".into(),
                label: lang
                    .pick("Max framerate (maxFps)", "最大帧率 (maxFps)")
                    .into(),
                meta: val("maxFps", "120"),
                tag: "edit".into(),
                installed: opts.contains_key("maxFps"),
            },
            PickerItem {
                id: "edit:lang".into(),
                label: lang
                    .pick("In-game language (lang)", "游戏语言 (lang)")
                    .into(),
                meta: val("lang", "en_us"),
                tag: "edit".into(),
                installed: opts.contains_key("lang"),
            },
            PickerItem {
                id: "edit:gamma".into(),
                label: lang.pick("Brightness (gamma)", "亮度 (gamma)").into(),
                meta: val("gamma", "1.0"),
                tag: "edit".into(),
                installed: opts.contains_key("gamma"),
            },
            PickerItem {
                id: "toggle:fullscreen".into(),
                label: lang
                    .pick("Toggle fullscreen", "切换全屏 (fullscreen)")
                    .into(),
                meta: val("fullscreen", "false"),
                tag: "toggle".into(),
                installed: opts.get("fullscreen").is_some_and(|v| v == "true"),
            },
            PickerItem {
                id: "toggle:enableVsync".into(),
                label: lang
                    .pick("Toggle VSync", "切换垂直同步 (enableVsync)")
                    .into(),
                meta: val("enableVsync", "true"),
                tag: "toggle".into(),
                installed: opts.get("enableVsync").is_some_and(|v| v == "true"),
            },
            PickerItem {
                id: "toggle:ao".into(),
                label: lang
                    .pick("Toggle smooth lighting (ao)", "切换平滑光照 (ao)")
                    .into(),
                meta: val("ao", "true"),
                tag: "toggle".into(),
                installed: opts.get("ao").is_some_and(|v| v == "true"),
            },
        ];
        self.modal = Some(Modal::Picker(PickerState::new(
            if lang == Lang::Chinese {
                format!("游戏选项 (options.txt) · {version}")
            } else {
                format!("Game Options (options.txt) · {version}")
            },
            lang.pick(
                "enter apply/edit · type to filter · esc close",
                "回车应用/编辑 · 输入过滤 · esc 关闭",
            ),
            PickerKind::GameOptions,
            items,
        )));
    }

    pub fn begin_server_pings(&mut self) {
        if self.server_ping_loading {
            return;
        }
        self.server_ping_loading = true;
        self.add_log(
            LogLevel::Info,
            self.lang().pick(
                "Pinging saved Minecraft servers…",
                "正在并发检测已保存服务器…",
            ),
        );
        jobs::start_server_pings(
            self.tx.clone(),
            self.game_dir.clone(),
            self.settings.active_version.clone(),
        );
    }

    pub fn open_ping_server_input(&mut self) {
        let lang = self.lang();
        self.modal = Some(Modal::Input {
            title: lang
                .pick("Ping Minecraft Server (SLP)", "检测 Minecraft 服务器 (SLP)")
                .into(),
            hint: lang
                .pick(
                    "Address as host or host:port (e.g. mc.hypixel.net)",
                    "输入服务器地址 host 或 host:port（例如 mc.hypixel.net）",
                )
                .into(),
            input: TextInput::new("").with_max_chars(128),
            action: InputAction::PingServer,
            error: None,
        });
    }

    pub fn open_add_server_input(&mut self) {
        let lang = self.lang();
        self.modal = Some(Modal::Input {
            title: lang.pick("Add Server Bookmark", "添加服务器书签").into(),
            hint: lang
                .pick(
                    "Format: Name=host:port  or just  host:port",
                    "格式：名称=host:port 或直接输入 host:port",
                )
                .into(),
            input: TextInput::new("").with_max_chars(160),
            action: InputAction::AddServerBookmark,
            error: None,
        });
    }

    pub fn remove_selected_server_bookmark(&mut self) {
        let lang = self.lang();
        let Some(entry) = self.server_pings.get(self.server_sel).cloned() else {
            self.toast(
                LogLevel::Warn,
                lang.pick("No server selected", "未选择服务器"),
            );
            return;
        };
        match crate::servers::remove_bookmark(&self.game_dir, &entry.address) {
            Ok(Some(_)) => {
                self.server_pings.remove(self.server_sel);
                self.server_sel = self
                    .server_sel
                    .min(self.server_pings.len().saturating_sub(1));
                self.log_and_toast(
                    LogLevel::Ok,
                    if lang == Lang::Chinese {
                        format!("已删除服务器书签：{}", entry.address)
                    } else {
                        format!("Removed server bookmark: {}", entry.address)
                    },
                );
            }
            Ok(None) => {
                self.toast(
                    LogLevel::Warn,
                    lang.pick(
                        "Only launcher bookmarks can be removed here (instance/servers.dat entries are read-only)",
                        "仅启动器书签可在此移除（实例配置/servers.dat 条目为只读）",
                    ),
                );
            }
            Err(error) => self.log_and_toast(LogLevel::Error, error.to_string()),
        }
    }

    pub fn set_selected_server_as_autojoin(&mut self) {
        let lang = self.lang();
        let Some(entry) = self.server_pings.get(self.server_sel).cloned() else {
            self.toast(
                LogLevel::Warn,
                lang.pick("No server selected", "未选择服务器"),
            );
            return;
        };
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick("No active version selected", "未选择活跃版本"),
            );
            return;
        };
        let manager = InstanceManager::new(&self.game_dir);
        let mut marker = manager.read_config(&version);
        marker.server = Some(entry.address.clone());
        match manager.write_config(&version, &marker) {
            Ok(()) => {
                self.refresh_local();
                self.log_and_toast(
                    LogLevel::Ok,
                    if lang == Lang::Chinese {
                        format!("实例 {version} 自动进服已设为 {}", entry.address)
                    } else {
                        format!("Auto-join for {version} set to {}", entry.address)
                    },
                );
            }
            Err(error) => self.log_and_toast(LogLevel::Error, error.to_string()),
        }
    }

    pub fn begin_game_log(&mut self) {
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("No active version selected", "未选择活跃版本"),
            );
            return;
        };
        self.begin_game_log_for(version);
    }

    pub fn begin_game_log_for(&mut self, version: String) {
        if self.game_log_loading {
            return;
        }
        self.log_target = Some(version.clone());
        self.game_log_loading = true;
        jobs::start_load_game_log(
            self.tx.clone(),
            self.game_dir.clone(),
            version,
            self.game_log_errors_only,
            false,
        );
    }

    pub fn begin_disk_stats(&mut self) {
        if self.disk_stats_loading {
            return;
        }
        self.disk_stats_loading = true;
        self.add_log(
            LogLevel::Info,
            self.lang()
                .pick("Scanning workspace disk usage…", "正在统计工作区磁盘占用…"),
        );
        jobs::start_disk_stats(self.tx.clone(), self.game_dir.clone());
    }

    pub fn confirm_set_all_mods(&mut self, enable: bool) {
        let lang = self.lang();
        if self.mods.is_empty() {
            self.toast(
                LogLevel::Info,
                lang.pick(
                    "No mods installed in the active instance",
                    "当前实例没有已安装模组",
                ),
            );
            return;
        }
        let target_count = self.mods.iter().filter(|m| m.enabled != enable).count();
        if target_count == 0 {
            self.toast(
                LogLevel::Info,
                if enable {
                    lang.pick("All mods are already enabled", "所有模组已处于启用状态")
                } else {
                    lang.pick("All mods are already disabled", "所有模组已处于禁用状态")
                },
            );
            return;
        }
        self.modal = Some(Modal::Confirm {
            title: if enable {
                lang.pick("Enable all mods", "批量启用全部模组").into()
            } else {
                lang.pick("Disable all mods", "批量禁用全部模组").into()
            },
            lines: vec![if lang == Lang::Chinese {
                format!(
                    "将{}当前实例中的 {target_count} 个模组？",
                    if enable { "启用" } else { "禁用" }
                )
            } else {
                format!(
                    "{} {target_count} mod(s) in the active instance?",
                    if enable { "Enable" } else { "Disable" }
                )
            }],
            action: ConfirmAction::SetAllMods(enable),
            danger: !enable,
        });
    }

    pub fn export_activity_log(&mut self) {
        let lang = self.lang();
        let path = self.game_dir.join("launcher_activity.log");
        let mut out = String::new();
        for entry in &self.logs {
            let secs = entry.at.as_secs();
            let tag = match entry.level {
                LogLevel::Ok => "OK",
                LogLevel::Warn => "WARN",
                LogLevel::Error => "ERR",
                LogLevel::Debug => "DBG",
                LogLevel::Info => "INFO",
            };
            out.push_str(&format!(
                "[{:02}:{:02}] [{tag}] {}\n",
                secs / 60,
                secs % 60,
                entry.text
            ));
        }
        match crate::util::atomic_write(&path, out.as_bytes()) {
            Ok(()) => self.log_and_toast(
                LogLevel::Ok,
                if lang == Lang::Chinese {
                    format!("活动日志已导出到 {}", path.display())
                } else {
                    format!("Exported activity log to {}", path.display())
                },
            ),
            Err(error) => self.log_and_toast(LogLevel::Error, error.to_string()),
        }
    }

    /// Check every installed jar against Modrinth in the background.
    pub fn begin_update_check(&mut self) {
        let lang = self.lang();
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        };
        if self.updates_loading {
            self.toast(
                LogLevel::Info,
                lang.pick("Update check already running", "更新检查正在进行"),
            );
            return;
        }
        self.updates_loading = true;
        self.updates_request = self.updates_request.wrapping_add(1);
        let request = self.updates_request;
        self.add_log(
            LogLevel::Info,
            if lang == Lang::Chinese {
                format!("正在检查 {version} 的模组更新…")
            } else {
                format!("Checking mod updates for {version}…")
            },
        );
        jobs::start_update_check(
            self.tx.clone(),
            request,
            self.game_dir.clone(),
            version,
            self.active_loader_id(),
        );
    }

    pub fn confirm_apply_updates(&mut self) {
        let lang = self.lang();
        if self.updates_loading {
            self.toast(
                LogLevel::Info,
                lang.pick("Wait for the update check", "请等待更新检查完成"),
            );
            return;
        }
        if self.mod_updates.is_empty() {
            self.toast(
                LogLevel::Info,
                lang.pick(
                    "No updates found. Press u to check.",
                    "没有可用更新。按 u 检查。",
                ),
            );
            return;
        }
        let count = self.mod_updates.len();
        self.modal = Some(Modal::Confirm {
            title: lang.pick("Apply mod updates", "应用模组更新").into(),
            lines: vec![
                if lang == Lang::Chinese {
                    format!("下载并替换 {count} 个模组？")
                } else {
                    format!("Download and replace {count} mod(s)?")
                },
                lang.pick(
                    "Disabled mods stay disabled; old files are removed.",
                    "已禁用的模组仍保持禁用；旧文件会被删除。",
                )
                .into(),
            ],
            action: ConfirmAction::ApplyUpdates,
            danger: false,
        });
    }

    fn begin_apply_updates(&mut self) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let Some(version) = self.settings.active_version.clone() else {
            return;
        };
        let updates = self.mod_updates.clone();
        if updates.is_empty() {
            return;
        }
        let id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = true;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            id,
            if lang == Lang::Chinese {
                format!("更新 {} 个模组", updates.len())
            } else {
                format!("Update {} mod(s)", updates.len())
            },
        ));
        progress::reset_cancel();
        progress::set_job(id);
        jobs::start_apply_updates(self.tx.clone(), id, self.game_dir.clone(), version, updates);
    }

    fn begin_export_modpack(&mut self, id: String, path: std::path::PathBuf) {
        let lang = self.lang();
        if self.job.as_ref().is_some_and(JobView::is_running) {
            self.toast(
                LogLevel::Warn,
                lang.pick("Wait for the current task to finish", "请等待当前任务完成"),
            );
            return;
        }
        let job_id = self.next_job_id;
        self.next_job_id += 1;
        self.pending_activate = None;
        self.pending_loader = None;
        self.pending_update_apply = false;
        self.show_job_panel = true;
        self.job = Some(JobView::new(
            job_id,
            if lang == Lang::Chinese {
                format!("导出整合包 {id}")
            } else {
                format!("Export modpack {id}")
            },
        ));
        progress::reset_cancel();
        progress::set_job(job_id);
        jobs::start_export_modpack(self.tx.clone(), job_id, self.game_dir.clone(), id, path);
    }

    pub fn open_remote_picker(&mut self) {
        let lang = self.lang();
        let mut picker = PickerState::new(
            lang.pick("Download Minecraft", "下载 Minecraft"),
            lang.pick(
                "Type to filter · enter select · r refresh · esc close",
                "输入以筛选 · 回车选择 · r 刷新 · esc 关闭",
            ),
            PickerKind::RemoteVersions,
            Vec::new(),
        );
        if let Some(items) = self.remote_versions.clone() {
            picker.set_items(items);
            self.modal = Some(Modal::Picker(picker));
        } else {
            picker.loading = true;
            self.modal = Some(Modal::Picker(picker));
            self.request_manifest(false);
        }
    }

    pub fn open_loader_picker(&mut self) {
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick(
                    "Download a Minecraft version before choosing a loader",
                    "请先下载 Minecraft 版本再选择加载器",
                ),
            );
            return;
        };
        let row = self.versions.iter().find(|row| row.id == version);
        let loaders = row.map(|row| row.loaders.clone()).unwrap_or_default();
        let lang = self.lang();
        let mut items = vec![PickerItem {
            id: "auto".into(),
            label: lang
                .pick("Auto · first detected", "自动 · 首个已安装")
                .into(),
            meta: lang
                .pick(
                    "Use the first installed loader, or vanilla if none",
                    "使用第一个已安装加载器；没有则使用原版",
                )
                .into(),
            tag: if self.settings.active_loader.is_none() {
                "active".into()
            } else {
                String::new()
            },
            installed: true,
        }];
        items.extend(
            [
                (
                    "fabric",
                    "Fabric",
                    lang.pick(
                        "Lightweight, fast updates, great mod compatibility",
                        "轻量、更新快、模组兼容性好",
                    ),
                ),
                (
                    "quilt",
                    "Quilt",
                    lang.pick(
                        "Community-driven Fabric-compatible mod loader",
                        "社区驱动的 Fabric 兼容模组加载器",
                    ),
                ),
                (
                    "forge",
                    "Forge",
                    lang.pick(
                        "Classic modding platform for large packs",
                        "经典大型整合包模组平台",
                    ),
                ),
                (
                    "neoforge",
                    "NeoForge",
                    lang.pick(
                        "Modern fork of Forge for 1.20.2+",
                        "面向 1.20.2+ 的现代 Forge 分支",
                    ),
                ),
            ]
            .into_iter()
            .map(|(id, label, meta)| {
                let installed = loaders
                    .iter()
                    .any(|value| value.eq_ignore_ascii_case(label));
                PickerItem {
                    id: id.into(),
                    label: format!("{label}  ·  Minecraft {version}"),
                    meta: meta.into(),
                    tag: if self.settings.active_loader.as_deref() == Some(id) {
                        "active".into()
                    } else if installed {
                        "installed".into()
                    } else {
                        "new".into()
                    },
                    installed,
                }
            }),
        );
        self.modal = Some(Modal::Picker(PickerState::new(
            lang.pick("Launch loader", "启动加载器"),
            lang.pick(
                "enter select installed · uninstalled entries install · esc close",
                "回车选择已安装项 · 未安装项会启动安装 · esc 关闭",
            ),
            PickerKind::Loaders,
            items,
        )));
    }

    fn open_installed_version_picker(&mut self) {
        if self.versions.is_empty() {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("No versions installed", "尚未安装任何版本"),
            );
            return;
        }
        let active = self.settings.active_version.clone();
        let items = self
            .versions
            .iter()
            .map(|row| PickerItem {
                id: row.id.clone(),
                label: row.id.clone(),
                meta: if self.lang() == Lang::Chinese {
                    format!(
                        "{} · {} 个模组{}",
                        version_kind_label(self.lang(), &row.kind),
                        row.mods_enabled,
                        if row.loaders.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", row.loaders.join("/"))
                        }
                    )
                } else {
                    format!(
                        "{} · {} mods{}",
                        row.kind,
                        row.mods_enabled,
                        if row.loaders.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", row.loaders.join("/"))
                        }
                    )
                },
                tag: if Some(&row.id) == active.as_ref() {
                    "active".into()
                } else {
                    String::new()
                },
                installed: true,
            })
            .collect();
        let lang = self.lang();
        let mut picker = PickerState::new(
            lang.pick("Select instance", "选择当前实例"),
            lang.pick(
                "Type to filter · Enter applies to CLI & TUI · Esc cancel",
                "输入筛选 · 回车同步 CLI 和 TUI · Esc 取消",
            ),
            PickerKind::InstalledVersions,
            items,
        );
        if let Some(index) = picker
            .items
            .iter()
            .position(|item| Some(&item.id) == active.as_ref())
        {
            picker.selected = index;
            picker.list_state.select(Some(index));
        }
        self.modal = Some(Modal::Picker(picker));
    }

    pub fn open_search(&mut self) {
        self.open_discover(DiscoverKind::Mods);
    }

    /// Open the discover overlay in browse mode for mods, packs, shaders, data packs or modpacks.
    pub fn open_discover(&mut self, kind: DiscoverKind) {
        if kind != DiscoverKind::Modpacks && self.settings.active_version.is_none() {
            self.toast(
                LogLevel::Warn,
                self.lang().pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        }
        self.search = SearchState::default();
        self.search.open = true;
        self.search.kind = kind;
        self.search.browse = true;
        self.search.sort = "downloads".into();
        self.search.focus = SearchFocus::Input;
        self.request_discover();
    }

    pub fn switch_discover_kind(&mut self, kind: DiscoverKind) {
        if self.search.kind == kind && !self.search.detail.open {
            return;
        }
        if kind != DiscoverKind::Modpacks && self.settings.active_version.is_none() {
            self.toast(
                LogLevel::Warn,
                self.lang().pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        }
        self.search.detail = ProjectDetailState::default();
        self.search.kind = kind;
        self.search.page = 0;
        self.search.category = None;
        self.search.results.clear();
        self.search.selected = 0;
        self.search.list_state = ListState::default();
        self.request_discover();
    }

    pub fn open_selected_search_detail(&mut self) {
        let Some(hit) = self.search.results.get(self.search.selected).cloned() else {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("No search result selected", "未选择搜索结果"),
            );
            return;
        };
        self.open_project_detail(hit.slug, hit.title, false);
    }

    pub fn drill_into_dependency(&mut self, slug: String, title: String) {
        if slug.is_empty() {
            return;
        }
        if self.search.detail.open && !self.search.detail.slug.is_empty() {
            let cur_slug = self.search.detail.slug.clone();
            let cur_title = self.search.detail.title.clone();
            if cur_slug != slug {
                self.search.detail.history.push((cur_slug, cur_title));
            }
        }
        self.open_project_detail(slug, title, true);
    }

    pub fn close_or_pop_detail(&mut self) {
        if let Some((prev_slug, prev_title)) = self.search.detail.history.pop() {
            self.open_project_detail(prev_slug, prev_title, true);
        } else {
            self.search.detail = ProjectDetailState::default();
            self.search.focus = SearchFocus::Results;
        }
    }

    pub fn open_project_detail(&mut self, slug: String, title: String, keep_history: bool) {
        let history = if keep_history {
            std::mem::take(&mut self.search.detail.history)
        } else {
            Vec::new()
        };
        let request = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1);
        self.search.open = true;
        self.search.detail = ProjectDetailState {
            open: true,
            slug: slug.clone(),
            title: if title.is_empty() {
                slug.clone()
            } else {
                title
            },
            loading: true,
            error: None,
            request,
            history,
            ..ProjectDetailState::default()
        };
        jobs::start_project_detail(
            self.tx.clone(),
            request,
            self.game_dir.clone(),
            slug,
            self.settings.active_version.clone(),
            self.active_loader_id(),
        );
    }

    fn request_discover(&mut self) {
        let version = self.settings.active_version.clone();
        if self.search.kind != DiscoverKind::Modpacks && version.is_none() {
            self.toast(
                LogLevel::Warn,
                self.lang().pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        }
        self.search.request = self.next_request_id;
        self.next_request_id += 1;
        self.search.loading = true;
        self.search.error = None;
        self.search.focus = SearchFocus::Input;
        let query = if self.search.browse {
            String::new()
        } else {
            self.search.input.value().trim().to_string()
        };
        jobs::start_search(
            self.tx.clone(),
            self.search.request,
            self.search.kind,
            query,
            version,
            self.active_loader_id(),
            self.search.page,
            self.search.sort.clone(),
            self.search.category.clone(),
            self.game_dir.clone(),
        );
    }

    fn submit_search(&mut self) {
        let query = self.search.input.value().trim().to_string();
        self.search.browse = query.is_empty();
        self.search.page = 0;
        self.search.sort = if self.search.browse {
            "downloads".into()
        } else {
            "relevance".into()
        };
        self.request_discover();
    }

    fn browse_search(&mut self) {
        self.search.input.clear();
        self.search.browse = true;
        self.search.page = 0;
        self.search.sort = "downloads".into();
        self.request_discover();
    }

    fn page_search(&mut self, delta: i32) {
        let next = (self.search.page as i32 + delta).max(0) as u32;
        if next == self.search.page {
            return;
        }
        self.search.page = next;
        self.request_discover();
    }

    fn cycle_search_category(&mut self) {
        if self.search.kind != DiscoverKind::Mods {
            return;
        }
        self.search.category = if self.search.category.is_some() {
            None
        } else {
            Some("optimization".into())
        };
        self.search.page = 0;
        self.request_discover();
    }

    pub fn confirm_detail_version_install(&mut self, use_recommended: bool) {
        let lang = self.lang();
        let zh = lang == Lang::Chinese;
        let Some(detail) = self.search.detail.detail.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick("Project detail is still loading", "项目详情仍在加载"),
            );
            return;
        };
        let ver = if use_recommended {
            match detail.recommended_version() {
                Some(v) => v.clone(),
                None => {
                    self.toast(
                        LogLevel::Warn,
                        lang.pick(
                            "No smart-recommended version matches the active instance; pick one manually",
                            "当前实例没有智能推荐版本，请从列表中手动选择",
                        ),
                    );
                    return;
                }
            }
        } else {
            match self.search.detail.selected_version() {
                Some(v) => v.clone(),
                None => {
                    self.toast(
                        LogLevel::Warn,
                        lang.pick("No version selected", "未选择任何版本"),
                    );
                    return;
                }
            }
        };
        let kind = detail.kind().unwrap_or(self.search.kind);
        if kind != DiscoverKind::Modpacks && self.settings.active_version.is_none() {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        }
        let target_mc = self
            .settings
            .active_version
            .clone()
            .unwrap_or_else(|| "?".into());
        let mc_preview = if ver.game_versions.is_empty() {
            "-".to_string()
        } else if ver.game_versions.len() > 5 {
            format!(
                "{} (+{})",
                ver.game_versions[..5].join(", "),
                ver.game_versions.len() - 5
            )
        } else {
            ver.game_versions.join(", ")
        };
        let loaders_preview = if ver.loaders.is_empty() {
            "-".to_string()
        } else {
            ver.loaders.join(", ")
        };
        let size_text = theme::format_bytes(ver.file_size);
        let mut lines = vec![
            if zh {
                format!(
                    "{} {} ({}) · {}",
                    if ver.recommended { "★ " } else { "" },
                    ver.version_number,
                    ver.version_type,
                    size_text
                )
            } else {
                format!(
                    "{}{} ({}) · {}",
                    if ver.recommended { "★ " } else { "" },
                    ver.version_number,
                    ver.version_type,
                    size_text
                )
            },
            if zh {
                format!("适配 MC：{mc_preview} · 加载器：{loaders_preview}")
            } else {
                format!("MC: {mc_preview} · Loaders: {loaders_preview}")
            },
        ];
        let mut danger = false;
        if !ver.is_compatible_for_target() {
            danger = true;
            lines.push(
                lang.pick(
                    "Warning: selected version may not match the active instance MC/loader!",
                    "警告：所选版本与当前实例的 MC 版本或加载器可能不兼容！",
                )
                .into(),
            );
        }
        let missing_req: Vec<&str> = ver
            .required_deps()
            .filter(|d| !d.installed)
            .map(|d| d.title.as_str())
            .collect();
        if !missing_req.is_empty() {
            lines.push(if zh {
                format!(
                    "缺少必需依赖：{}{}",
                    missing_req.join(", "),
                    if kind == DiscoverKind::Mods {
                        "（将自动安装）"
                    } else {
                        ""
                    }
                )
            } else {
                format!(
                    "Missing required deps: {}{}",
                    missing_req.join(", "),
                    if kind == DiscoverKind::Mods {
                        " (auto-installed)"
                    } else {
                        ""
                    }
                )
            });
        }
        let conflicts = ver.incompatible_installed();
        if !conflicts.is_empty() {
            danger = true;
            let names: Vec<&str> = conflicts.iter().map(|d| d.title.as_str()).collect();
            lines.push(if zh {
                format!("冲突警告：与已安装项目不兼容 — {}", names.join(", "))
            } else {
                format!("Conflict warning: incompatible with {}", names.join(", "))
            });
        }

        let (title, action) = match kind {
            DiscoverKind::Mods => {
                lines.push(if zh {
                    format!("目标实例：Minecraft {target_mc}")
                } else {
                    format!("Target instance: Minecraft {target_mc}")
                });
                let loader_override = if self.active_loader_id().is_some() {
                    None
                } else {
                    ver.loaders.first().cloned()
                };
                (
                    if zh {
                        format!("安装模组 {} {}", detail.title, ver.version_number)
                    } else {
                        format!("Install mod {} {}", detail.title, ver.version_number)
                    },
                    ConfirmAction::InstallMod {
                        slug: detail.slug,
                        title: detail.title,
                        version_id: Some(ver.id),
                        loader_override,
                    },
                )
            }
            DiscoverKind::ResourcePacks => {
                lines.push(
                    lang.pick(
                        "Saved to resourcepacks/ and enabled automatically.",
                        "将保存到 resourcepacks/ 并自动启用。",
                    )
                    .into(),
                );
                (
                    if zh {
                        format!("安装资源包 {} {}", detail.title, ver.version_number)
                    } else {
                        format!(
                            "Install resource pack {} {}",
                            detail.title, ver.version_number
                        )
                    },
                    ConfirmAction::InstallResourcePack {
                        slug: detail.slug,
                        title: detail.title,
                        version_id: Some(ver.id),
                    },
                )
            }
            DiscoverKind::Shaders => {
                let support = ShaderSupport::from_labels(
                    ver.loaders
                        .iter()
                        .chain(detail.supported_loaders.iter())
                        .map(String::as_str),
                );
                lines.push(
                    lang.pick(
                        "Saved to shaderpacks/ and enabled for the next launch.",
                        "将保存到 shaderpacks/ 并在下次启动时启用。",
                    )
                    .into(),
                );
                (
                    if zh {
                        format!("安装光影包 {} {}", detail.title, ver.version_number)
                    } else {
                        format!("Install shader {} {}", detail.title, ver.version_number)
                    },
                    ConfirmAction::InstallShader {
                        slug: detail.slug,
                        title: detail.title,
                        version_id: Some(ver.id),
                        support,
                    },
                )
            }
            DiscoverKind::DataPacks => {
                lines.push(
                    lang.pick(
                        "Saved to datapacks/ inside the active instance.",
                        "将保存到当前实例的 datapacks/ 目录。",
                    )
                    .into(),
                );
                (
                    if zh {
                        format!("安装数据包 {} {}", detail.title, ver.version_number)
                    } else {
                        format!("Install data pack {} {}", detail.title, ver.version_number)
                    },
                    ConfirmAction::InstallDataPack {
                        slug: detail.slug,
                        title: detail.title,
                        version_id: Some(ver.id),
                    },
                )
            }
            DiscoverKind::Modpacks => {
                lines.push(
                    lang.pick(
                        "Downloads the .mrpack and imports it as a new isolated instance.",
                        "将下载 .mrpack 并自动导入为独立实例。",
                    )
                    .into(),
                );
                (
                    if zh {
                        format!("安装整合包 {} {}", detail.title, ver.version_number)
                    } else {
                        format!("Install modpack {} {}", detail.title, ver.version_number)
                    },
                    ConfirmAction::InstallModpack {
                        slug: detail.slug,
                        title: detail.title,
                        version_id: Some(ver.id),
                    },
                )
            }
        };
        self.modal = Some(Modal::Confirm {
            title,
            lines,
            action,
            danger,
        });
    }

    fn confirm_search_install(&mut self) {
        let Some(hit) = self.search.results.get(self.search.selected).cloned() else {
            self.toast(
                LogLevel::Warn,
                self.lang()
                    .pick("No search result selected", "未选择搜索结果"),
            );
            return;
        };
        let version = self
            .settings
            .active_version
            .clone()
            .unwrap_or_else(|| "?".into());
        let kind = self.search.kind;
        self.search.open = false;
        let lang = self.lang();
        if kind == DiscoverKind::Mods && hit.installed {
            let suffix = hit
                .installed_version
                .as_deref()
                .map(|version| format!(" ({version})"))
                .unwrap_or_default();
            self.log_and_toast(
                LogLevel::Info,
                if lang == Lang::Chinese {
                    format!(
                        "{} 已安装{}；用 update-mods --apply 更新。",
                        hit.title, suffix
                    )
                } else {
                    format!(
                        "{} is already installed{}; use update-mods --apply to update.",
                        hit.title, suffix
                    )
                },
            );
            return;
        }
        match kind {
            DiscoverKind::Mods => {
                let loader_line = self
                    .active_loader()
                    .map(|loader| {
                        if lang == Lang::Chinese {
                            format!("加载器：{loader}")
                        } else {
                            format!("Loader: {loader}")
                        }
                    })
                    .unwrap_or_else(|| {
                        lang.pick(
                            "No mod loader detected; vanilla may ignore mods.",
                            "未检测到模组加载器；原版可能忽略模组。",
                        )
                        .into()
                    });
                self.modal = Some(Modal::Confirm {
                    title: if lang == Lang::Chinese {
                        format!("安装 {}", hit.title)
                    } else {
                        format!("Install {}", hit.title)
                    },
                    lines: vec![
                        if lang == Lang::Chinese {
                            format!("为 Minecraft {version} 安装 {}？", hit.title)
                        } else {
                            format!("Install {} for Minecraft {version}?", hit.title)
                        },
                        loader_line,
                        lang.pick(
                            "Required dependencies are installed automatically.",
                            "必需的依赖会自动安装。",
                        )
                        .into(),
                    ],
                    action: ConfirmAction::InstallMod {
                        slug: hit.slug,
                        title: hit.title,
                        version_id: None,
                        loader_override: None,
                    },
                    danger: false,
                });
            }
            DiscoverKind::ResourcePacks => {
                self.modal = Some(Modal::Confirm {
                    title: if lang == Lang::Chinese {
                        format!("安装资源包 {}", hit.title)
                    } else {
                        format!("Install resource pack {}", hit.title)
                    },
                    lines: vec![
                        if lang == Lang::Chinese {
                            format!("为 Minecraft {version} 下载 {}？", hit.title)
                        } else {
                            format!("Download {} for Minecraft {version}?", hit.title)
                        },
                        lang.pick(
                            "It is saved to resourcepacks/ and enabled for the next launch.",
                            "将保存到 resourcepacks/ 并在下次启动时启用。",
                        )
                        .into(),
                    ],
                    action: ConfirmAction::InstallResourcePack {
                        slug: hit.slug,
                        title: hit.title,
                        version_id: None,
                    },
                    danger: false,
                });
            }
            DiscoverKind::Shaders => {
                let support = ShaderSupport::from_labels(hit.loaders.iter().map(String::as_str));
                let status = crate::content::ContentManager::new(&self.game_dir)
                    .shader_loader_status(&version);
                let mut lines = vec![
                    if lang == Lang::Chinese {
                        format!("为 Minecraft {version} 下载 {}？", hit.title)
                    } else {
                        format!("Download {} for Minecraft {version}?", hit.title)
                    },
                    if lang == Lang::Chinese {
                        format!("光影加载器支持：{}", support.summary(true))
                    } else {
                        format!("Shader loaders: {}", support.summary(false))
                    },
                    if lang == Lang::Chinese {
                        format!(
                            "Iris：{} · OptiFine：{}",
                            if status.iris {
                                "已安装"
                            } else {
                                "未安装"
                            },
                            if status.optifine {
                                "已安装"
                            } else {
                                "未安装"
                            }
                        )
                    } else {
                        format!(
                            "Iris: {} · OptiFine: {}",
                            if status.iris { "installed" } else { "missing" },
                            if status.optifine {
                                "installed"
                            } else {
                                "missing"
                            }
                        )
                    },
                    lang.pick(
                        "It is saved to shaderpacks/ and enabled for the next launch.",
                        "将保存到 shaderpacks/ 并在下次启动时启用。",
                    )
                    .into(),
                ];
                if support.iris && !status.iris {
                    lines.push(
                        lang.pick(
                            "You will be offered to install Iris after the download.",
                            "下载后会提示安装 Iris。",
                        )
                        .into(),
                    );
                }
                if !support.iris && support.optifine && !status.optifine {
                    lines.push(
                        lang.pick(
                            "OptiFine is required; install it manually from optifine.net.",
                            "需要 OptiFine；请从 optifine.net 手动安装。",
                        )
                        .into(),
                    );
                }
                self.modal = Some(Modal::Confirm {
                    title: if lang == Lang::Chinese {
                        format!("安装光影包 {}", hit.title)
                    } else {
                        format!("Install shader pack {}", hit.title)
                    },
                    lines,
                    action: ConfirmAction::InstallShader {
                        slug: hit.slug,
                        title: hit.title,
                        version_id: None,
                        support,
                    },
                    danger: false,
                });
            }
            DiscoverKind::DataPacks => {
                self.modal = Some(Modal::Confirm {
                    title: if lang == Lang::Chinese {
                        format!("安装数据包 {}", hit.title)
                    } else {
                        format!("Install data pack {}", hit.title)
                    },
                    lines: vec![
                        if lang == Lang::Chinese {
                            format!("为 Minecraft {version} 下载数据包 {}？", hit.title)
                        } else {
                            format!("Download data pack {} for Minecraft {version}?", hit.title)
                        },
                        lang.pick(
                            "Saved to datapacks/ inside the active instance.",
                            "将保存到当前实例的 datapacks/ 目录。",
                        )
                        .into(),
                    ],
                    action: ConfirmAction::InstallDataPack {
                        slug: hit.slug,
                        title: hit.title,
                        version_id: None,
                    },
                    danger: false,
                });
            }
            DiscoverKind::Modpacks => {
                self.modal = Some(Modal::Confirm {
                    title: if lang == Lang::Chinese {
                        format!("安装整合包 {}", hit.title)
                    } else {
                        format!("Install modpack {}", hit.title)
                    },
                    lines: vec![
                        if lang == Lang::Chinese {
                            format!("下载并导入整合包 {}？", hit.title)
                        } else {
                            format!("Download and import modpack {}?", hit.title)
                        },
                        lang.pick(
                            "Imports the .mrpack into a new isolated instance.",
                            "会将 .mrpack 导入为新的独立实例。",
                        )
                        .into(),
                    ],
                    action: ConfirmAction::InstallModpack {
                        slug: hit.slug,
                        title: hit.title,
                        version_id: None,
                    },
                    danger: false,
                });
            }
        }
    }

    fn confirm_optimize_mods(&mut self) {
        let lang = self.lang();
        let Some(version) = self.settings.active_version.clone() else {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Select an installed version first",
                    "请先选择一个已安装版本",
                ),
            );
            return;
        };
        let loader = self.active_loader_id().or_else(|| {
            InstanceManager::new(&self.game_dir)
                .loaders(&version)
                .first()
                .cloned()
        });
        let Some(loader) = loader else {
            self.toast(
                LogLevel::Warn,
                lang.pick(
                    "Install Fabric, NeoForge or Forge before adding optimization mods",
                    "请先安装 Fabric、NeoForge 或 Forge 再添加优化模组",
                ),
            );
            return;
        };
        self.modal = Some(Modal::Confirm {
            title: lang
                .pick("Install optimization mods", "安装优化模组")
                .into(),
            lines: vec![
                if lang == Lang::Chinese {
                    format!("为 Minecraft {version}（{loader}）安装推荐的优化模组？")
                } else {
                    format!(
                        "Install the recommended optimization mods for {version} ({loader})?"
                    )
                },
                lang.pick(
                    "Already installed mods are skipped; required dependencies are installed automatically.",
                    "已安装的模组会跳过；必需依赖会自动安装。",
                )
                .into(),
            ],
            action: ConfirmAction::InstallOptimizations,
            danger: false,
        });
    }

    fn toggle_selected_mod(&mut self) {
        let Some(version) = self.settings.active_version.clone() else {
            return;
        };
        let Some(mod_row) = self.selected_mod().cloned() else {
            return;
        };
        let manager = ModManager::new(&self.game_dir);
        let changed = if mod_row.enabled {
            manager.disable_mod(&mod_row.file, &version)
        } else {
            manager.enable_mod(&mod_row.file, &version)
        };
        if changed {
            self.refresh_mods();
            let lang = self.lang();
            let message = if lang == Lang::Chinese {
                format!(
                    "{} 已{}",
                    mod_row.display,
                    if mod_row.enabled { "禁用" } else { "启用" }
                )
            } else {
                format!(
                    "{} {}",
                    mod_row.display,
                    if mod_row.enabled {
                        "disabled"
                    } else {
                        "enabled"
                    }
                )
            };
            self.log_and_toast(LogLevel::Ok, message);
        } else {
            self.toast(
                LogLevel::Warn,
                self.lang().pick(
                    "Could not toggle that mod (another file may conflict)",
                    "无法切换该模组（可能与其他文件冲突）",
                ),
            );
        }
    }

    // ── backend events ────────────────────────────────────────────

    pub fn handle_backend(&mut self, event: BackendEvent) {
        self.note_activity();
        match event {
            BackendEvent::JobStarted { id, title } => {
                if let Some(job) = self.job.as_mut() {
                    if job.id == id {
                        // The frontend already created a localized title.
                        let display = job.title.clone();
                        job.add_log(LogLevel::Info, display);
                        let _ = title;
                    }
                }
            }
            BackendEvent::Phase {
                id,
                index,
                total,
                label,
            } => {
                let is_current = self.job.as_ref().is_some_and(|job| job.id == id);
                if is_current {
                    if let Some(job) = self.job.as_mut() {
                        job.on_phase(index, total, label.clone());
                    }
                    self.add_log(
                        LogLevel::Info,
                        format!(
                            "[{index}/{total}] {}",
                            i18n::localize_job_phase(self.lang(), &label)
                        ),
                    );
                }
            }
            BackendEvent::Log { id, level, text } => {
                let text = i18n::localize_job_log(self.lang(), &text);
                if self.job.as_ref().is_some_and(|job| job.id == id) {
                    if let Some(job) = self.job.as_mut() {
                        job.add_log(level, text.clone());
                    }
                    self.add_log(level, text);
                } else {
                    self.add_log(level, text);
                }
            }
            BackendEvent::Transfer { id, transfer } => {
                if let Some(job) = self.job.as_mut() {
                    if job.id == id {
                        job.on_transfer(transfer);
                    }
                }
            }
            BackendEvent::Batch { id, batch } => {
                if let Some(job) = self.job.as_mut() {
                    if job.id == id {
                        job.on_batch(batch);
                    }
                }
            }
            BackendEvent::Doctor { report } => {
                self.doctor_loading = false;
                let fails = report.failures();
                let warns = report.warnings();
                self.doctor_report = Some(report);
                let lang = self.lang();
                let level = if fails > 0 {
                    LogLevel::Error
                } else if warns > 0 {
                    LogLevel::Warn
                } else {
                    LogLevel::Ok
                };
                self.log_and_toast(
                    level,
                    if lang == Lang::Chinese {
                        format!("环境诊断完成：{fails} 错误 · {warns} 警告")
                    } else {
                        format!("Doctor finished: {fails} error(s), {warns} warning(s)")
                    },
                );
            }
            BackendEvent::Speedtest {
                results,
                recommended,
            } => {
                self.speedtest_loading = false;
                self.speedtest_results = results;
                self.speedtest_recommended = Some(recommended.clone());
                let lang = self.lang();
                self.log_and_toast(
                    LogLevel::Ok,
                    if lang == Lang::Chinese {
                        format!("镜像测速完成 · 推荐：{recommended}（按 a 应用）")
                    } else {
                        format!(
                            "Speedtest complete · recommended: {recommended} (press a to apply)"
                        )
                    },
                );
            }
            BackendEvent::PrunePlan { plan } => {
                self.prune_loading = false;
                let lang = self.lang();
                match plan {
                    Ok(plan) => {
                        let files = plan.libraries.len() + plan.assets.len();
                        let bytes = theme::format_bytes(plan.bytes);
                        self.prune_plan = Some(plan);
                        self.log_and_toast(
                            LogLevel::Info,
                            if files == 0 {
                                lang.pick("Cache scan: nothing unused", "缓存扫描：没有冗余文件")
                                    .into()
                            } else if lang == Lang::Chinese {
                                format!("发现 {files} 个冗余缓存（{bytes}）· 按 y 确认清理")
                            } else {
                                format!("Found {files} unused file(s) ({bytes}) · press y to prune")
                            },
                        );
                    }
                    Err(error) => {
                        self.log_and_toast(LogLevel::Error, error);
                    }
                }
            }
            BackendEvent::ServerPings { entries, ad_hoc } => {
                self.server_ping_loading = false;
                let lang = self.lang();
                if ad_hoc {
                    if let Some(entry) = entries.into_iter().next() {
                        let (level, summary) = if let Some(status) = &entry.status {
                            (
                                LogLevel::Ok,
                                format!(
                                    "{} · {}ms · {}/{}",
                                    entry.address,
                                    status.latency_ms,
                                    status.players_online,
                                    status.players_max
                                ),
                            )
                        } else {
                            (
                                LogLevel::Warn,
                                format!(
                                    "{} · {}",
                                    entry.address,
                                    entry.error.as_deref().unwrap_or("offline")
                                ),
                            )
                        };
                        if let Some(pos) = self
                            .server_pings
                            .iter()
                            .position(|s| s.address.eq_ignore_ascii_case(&entry.address))
                        {
                            self.server_pings[pos] = entry;
                            self.server_sel = pos;
                        } else {
                            self.server_pings.insert(0, entry);
                            self.server_sel = 0;
                        }
                        self.log_and_toast(level, summary);
                    }
                } else {
                    let online = entries.iter().filter(|e| e.status.is_some()).count();
                    let total = entries.len();
                    self.server_pings = entries;
                    self.server_sel = self
                        .server_sel
                        .min(self.server_pings.len().saturating_sub(1));
                    self.log_and_toast(
                        if total == 0 {
                            LogLevel::Info
                        } else if online > 0 {
                            LogLevel::Ok
                        } else {
                            LogLevel::Warn
                        },
                        if total == 0 {
                            lang.pick(
                                "No saved servers yet · press + to add a bookmark or P to ping any host",
                                "暂无保存的服务器 · 按 + 添加书签或按 P 临时测速",
                            )
                            .to_string()
                        } else if lang == Lang::Chinese {
                            format!("服务器测速完成：{online}/{total} 在线")
                        } else {
                            format!("Server ping complete: {online}/{total} online")
                        },
                    );
                }
            }
            BackendEvent::DiskStats { stats } => {
                self.disk_stats_loading = false;
                let total = theme::format_bytes(stats.total_bytes);
                let count = stats.instances.len();
                self.disk_stats = Some(stats);
                let lang = self.lang();
                self.log_and_toast(
                    LogLevel::Ok,
                    if lang == Lang::Chinese {
                        format!("磁盘统计完成：总计 {total}（{count} 个实例）")
                    } else {
                        format!("Disk scan complete: {total} total across {count} instance(s)")
                    },
                );
            }
            BackendEvent::GameLog { instance, snapshot } => {
                if self.log_target.as_deref() != Some(&instance) {
                    return;
                }
                self.game_log_loading = false;
                let lang = self.lang();
                match snapshot {
                    Some(snap) => {
                        let shown = snap.lines.len();
                        self.game_log_scroll = shown.saturating_sub(12);
                        self.game_log = Some(snap);
                        self.add_log(
                            LogLevel::Info,
                            if lang == Lang::Chinese {
                                format!("已载入 {instance} 游戏日志（{shown} 行）")
                            } else {
                                format!("Loaded game log for {instance} ({shown} lines)")
                            },
                        );
                    }
                    None => {
                        self.game_log = None;
                        self.game_log_scroll = 0;
                        self.toast(
                            LogLevel::Info,
                            if lang == Lang::Chinese {
                                format!("实例 {instance} 暂无日志文件")
                            } else {
                                format!("No game log found for {instance}")
                            },
                        );
                    }
                }
            }
            BackendEvent::Finished { id, result } => self.finish_job(id, result),
            BackendEvent::Search {
                request,
                query,
                result,
            } => {
                if request != self.search.request {
                    return;
                }
                self.search.loading = false;
                match result {
                    Ok(value) => {
                        self.search.total_hits = value["total_hits"].as_u64().unwrap_or(0);
                        self.search.results = parse_search_hits(&value);
                        self.search.selected = 0;
                        self.search.list_state = ListState::default();
                        if !self.search.results.is_empty() {
                            self.search.list_state.select(Some(0));
                            self.search.focus = SearchFocus::Results;
                        }
                        let kind = self.search.kind;
                        let message = if self.lang() == Lang::Chinese {
                            if query.is_empty() {
                                format!(
                                    "Modrinth {}：第 {} 页，{} 个结果",
                                    kind.title(true),
                                    self.search.page + 1,
                                    self.search.results.len()
                                )
                            } else {
                                format!(
                                    "Modrinth {}：{} 个结果，关键词 \"{}\"",
                                    kind.title(true),
                                    self.search.results.len(),
                                    query
                                )
                            }
                        } else if query.is_empty() {
                            format!(
                                "Modrinth {}: page {}, {} result(s)",
                                kind.title(false),
                                self.search.page + 1,
                                self.search.results.len()
                            )
                        } else {
                            format!(
                                "Modrinth {}: {} result(s) for \"{}\"",
                                kind.title(false),
                                self.search.results.len(),
                                query
                            )
                        };
                        self.add_log(LogLevel::Info, message);
                    }
                    Err(error) => {
                        let error = theme::one_line(&error, 400);
                        self.search.error = Some(error.clone());
                        let prefix = self.lang().pick("Search failed", "搜索失败");
                        self.add_log(LogLevel::Error, format!("{prefix}: {error}"));
                        self.toast(LogLevel::Error, error);
                    }
                }
            }
            BackendEvent::ProjectDetail {
                request,
                slug,
                result,
            } => {
                if request != self.search.detail.request {
                    return;
                }
                self.search.detail.loading = false;
                let lang = self.lang();
                match result {
                    Ok(boxed_detail) => {
                        let detail = *boxed_detail;
                        let has_compat = detail
                            .versions
                            .iter()
                            .any(crate::discover::VersionDetail::is_compatible_for_target);
                        let version_count = detail.versions.len();
                        let title = detail.title.clone();
                        self.search.detail.title = title.clone();
                        self.search.detail.slug = detail.slug.clone();
                        self.search.detail.error = None;
                        self.search.detail.compatible_only = has_compat;
                        self.search.detail.mc_filter = None;
                        self.search.detail.loader_filter = None;
                        self.search.detail.detail = Some(detail);
                        self.search.detail.select_recommended_if_visible();
                        self.add_log(
                            LogLevel::Info,
                            if lang == Lang::Chinese {
                                format!("已载入项目详情：{title}（{version_count} 个版本）")
                            } else {
                                format!("Loaded project detail: {title} ({version_count} versions)")
                            },
                        );
                    }
                    Err(error) => {
                        let error = theme::one_line(&error, 400);
                        self.search.detail.error = Some(error.clone());
                        let prefix = lang.pick("Project detail failed", "项目详情加载失败");
                        self.add_log(LogLevel::Error, format!("{prefix} ({slug}): {error}"));
                        self.toast(LogLevel::Error, error);
                    }
                }
            }
            BackendEvent::Manifest { request, result } => {
                if request != self.manifest_request {
                    return;
                }
                match result {
                    Ok(value) => {
                        let items = parse_remote_versions(&value, &self.versions);
                        self.remote_versions = Some(items.clone());
                        if let Some(Modal::Picker(picker)) = self.modal.as_mut() {
                            if picker.kind == PickerKind::RemoteVersions {
                                picker.set_items(items);
                                picker.loading = false;
                                picker.error = None;
                            }
                        }
                        let count = self.remote_versions.as_ref().map(Vec::len).unwrap_or(0);
                        self.add_log(
                            LogLevel::Info,
                            if self.lang() == Lang::Chinese {
                                format!("版本清单已加载（{count} 个版本）")
                            } else {
                                format!("Version manifest loaded ({count} versions)")
                            },
                        );
                    }
                    Err(error) => {
                        let error = theme::one_line(&error, 400);
                        if let Some(Modal::Picker(picker)) = self.modal.as_mut() {
                            if picker.kind == PickerKind::RemoteVersions {
                                picker.loading = false;
                                picker.error = Some(error.clone());
                            }
                        }
                        let prefix = self
                            .lang()
                            .pick("Version manifest failed", "版本清单加载失败");
                        self.add_log(LogLevel::Error, format!("{prefix}: {error}"));
                        self.toast(LogLevel::Error, error);
                    }
                }
            }
            BackendEvent::ModUpdates { request, result } => {
                if request != self.updates_request {
                    return;
                }
                self.updates_loading = false;
                let lang = self.lang();
                match result {
                    Ok(updates) => {
                        let count = updates.len();
                        self.mod_updates = updates;
                        self.refresh_mods();
                        if count == 0 {
                            self.log_and_toast(
                                LogLevel::Ok,
                                lang.pick(
                                    "All installed mods are up to date",
                                    "所有已安装模组均为最新",
                                ),
                            );
                        } else {
                            let lines: Vec<String> = self
                                .mod_updates
                                .iter()
                                .map(|update| {
                                    format!(
                                        "{} {} -> {}",
                                        update.project, update.current, update.latest
                                    )
                                })
                                .collect();
                            for line in lines {
                                self.add_log(LogLevel::Info, line);
                            }
                            let message = if lang == Lang::Chinese {
                                format!("{count} 个模组可更新 · 按 U 应用")
                            } else {
                                format!("{count} update(s) available · press U to apply")
                            };
                            self.log_and_toast(LogLevel::Ok, message);
                        }
                    }
                    Err(error) => {
                        let error = theme::one_line(&error, 400);
                        let prefix = lang.pick("Update check failed", "更新检查失败");
                        self.add_log(LogLevel::Error, format!("{prefix}: {error}"));
                        self.toast(LogLevel::Error, error);
                    }
                }
            }
            BackendEvent::Java { path, major } => {
                self.java_probing = false;
                self.java_path = path;
                self.java_major = major;
                if let Some(path) = self.java_path.as_ref() {
                    let major = major.map(|m| m.to_string()).unwrap_or_else(|| "?".into());
                    self.add_log(
                        LogLevel::Debug,
                        if self.lang() == Lang::Chinese {
                            format!("Java {major}：{path}")
                        } else {
                            format!("Java {major} at {path}")
                        },
                    );
                } else {
                    self.add_log(
                        LogLevel::Warn,
                        self.lang()
                            .pick("No Java installation detected", "未检测到 Java 安装"),
                    );
                }
            }
        }
    }

    fn finish_job(&mut self, id: u64, result: Result<String, String>) {
        if self.job.as_ref().is_none_or(|job| job.id != id) {
            return;
        }
        progress::set_job(0);
        let cancelled =
            matches!(&result, Err(error) if error.to_ascii_lowercase().contains("cancel"));
        match result {
            Ok(message) => {
                let message = i18n::localize_job_result(self.lang(), &message);
                if let Some(job) = self.job.as_mut() {
                    job.finished = Some(Ok(message.clone()));
                    job.finished_at = Some(Instant::now());
                }
                self.log_and_toast(LogLevel::Ok, message);
                self.spawn_particles(theme::palette().green, 34);
                let activated = self.pending_activate.take();
                if let Some(version) = activated.as_ref() {
                    self.settings.active_loader = None;
                    self.settings.active_version = Some(version.clone());
                    self.save_settings_silent();
                }
                if let Some(loader) = self.pending_loader.take() {
                    self.settings.active_loader = Some(loader);
                    self.save_settings_silent();
                }
                if self.pending_update_apply {
                    self.pending_update_apply = false;
                    self.mod_updates.clear();
                    self.refresh_mods();
                }
                self.refresh_local();
                if let Some((title, support)) = self.pending_shader_loader.take() {
                    self.prompt_shader_loader(title, support);
                }
                if let Some(version) = activated {
                    if let Some(index) = self.versions.iter().position(|row| row.id == version) {
                        self.version_sel = index;
                        self.version_state.select(Some(index));
                    }
                }
            }
            Err(error) => {
                if cancelled {
                    self.job = None;
                    self.pending_activate = None;
                    self.pending_loader = None;
                    self.pending_update_apply = false;
                    self.pending_shader_loader = None;
                    self.log_and_toast(
                        LogLevel::Warn,
                        self.lang().pick("Task cancelled", "任务已取消"),
                    );
                    return;
                }
                let error = theme::one_line(&error, 400);
                self.pending_activate = None;
                self.pending_loader = None;
                self.pending_update_apply = false;
                self.pending_shader_loader = None;
                if let Some(job) = self.job.as_mut() {
                    job.finished = Some(Err(error.clone()));
                    job.finished_at = Some(Instant::now());
                }
                self.log_and_toast(LogLevel::Error, error);
                self.refresh_local();
            }
        }
    }

    // ── suspended terminal tasks ─────────────────────────────────

    pub fn perform_suspended(&mut self, task: SuspendTask) -> Result<String, String> {
        match task {
            SuspendTask::Launch => self.perform_launch(),
            SuspendTask::CurseForge => crate::curseforge::interactive(
                &self.game_dir,
                self.settings.active_version.as_deref(),
            )
            .map_err(|e| e.to_string()),
            SuspendTask::Login(mode) => self.perform_login(mode),
            SuspendTask::External(remove) => {
                let id = self
                    .settings
                    .active_version
                    .as_deref()
                    .ok_or("Select an active instance")?;
                if remove {
                    let answer = crate::yggdrasil::prompt(&format!(
                        "Unbind {id}? y = local, revoke = server + local / 解绑 [y/revoke/N] "
                    ))
                    .map_err(|e| e.to_string())?;
                    if !matches!(answer.as_str(), "y" | "revoke") {
                        return Err("Cancelled".into());
                    }
                    crate::yggdrasil::logout(&self.game_dir, id, answer == "revoke")
                        .map_err(|e| e.to_string())
                } else {
                    crate::yggdrasil::login(&self.game_dir, id, None).map_err(|e| e.to_string())
                }
            }
        }
    }

    fn perform_launch(&mut self) -> Result<String, String> {
        let lang = self.lang();
        let version = self.settings.active_version.clone().ok_or_else(|| {
            lang.pick("No active version selected", "未选择活跃版本")
                .to_string()
        })?;
        // An explicit loader choice is validated by refresh_local; auto mode
        // lets the launcher core pick the first valid detected profile.
        let loader = self.settings.active_loader.clone();
        let marker = InstanceManager::new(&self.game_dir).read_config(&version);
        let (global_w, global_h) = self.settings.window();
        let width = marker.width.or(global_w);
        let height = marker.height.or(global_h);
        let ram = marker.ram_mb.unwrap_or(self.settings.ram_mb);
        let fullscreen = marker.fullscreen.unwrap_or(self.settings.fullscreen);
        let server = marker.server.clone();
        let gc = marker
            .gc
            .as_deref()
            .and_then(|value| crate::launcher::GcPreset::parse(value).ok())
            .unwrap_or_else(|| self.settings.gc_preset());
        let extra_jvm = marker
            .jvm_args
            .as_deref()
            .and_then(|raw| crate::split_args(raw).ok())
            .unwrap_or_else(|| self.settings.jvm_arguments());
        let java_override = marker
            .java
            .as_deref()
            .filter(|j| !j.trim().is_empty())
            .or_else(|| {
                let trimmed = self.settings.java.trim();
                (!trimmed.is_empty()).then_some(trimmed)
            });

        if lang == Lang::Chinese {
            println!("\n  Hot-RS-Launcher  ·  正在启动 Minecraft {version}");
            println!("  游戏退出后终端会回到这里。\n");
        } else {
            println!("\n  Hot-RS-Launcher  ·  starting Minecraft {version}");
            println!("  Terminal control returns here when the game exits.\n");
        }
        if let Some(java_path) = java_override {
            self.launcher.set_java(java_path).map_err(|e| {
                if lang == Lang::Chinese {
                    format!("Java 路径无效：{e}")
                } else {
                    format!("Invalid Java path: {e}")
                }
            })?;
        } else {
            self.launcher.clear_java();
        }
        // Account metadata may have been edited natively by the TUI. Reload
        // from disk so logout/login/default changes are not lost or bypassed.
        let accounts = AccountManager::new(&self.game_dir).map_err(|e| {
            if lang == Lang::Chinese {
                format!("无法加载账号：{e}")
            } else {
                format!("Cannot load accounts: {e}")
            }
        })?;
        self.launcher.accounts = accounts;
        let account = self
            .launcher
            .accounts
            .for_instance(&version, false)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| {
                lang.pick(
                    "No account with usable credentials. Log in again.",
                    "没有可用账号，请重新登录。",
                )
                .to_string()
            })?;
        let _ = std::io::stdout().flush();
        let options = crate::launcher::LaunchOptions {
            version: Some(version.clone()),
            ram_mb: ram,
            loader,
            width,
            height,
            extra_jvm,
            gc,
            fullscreen,
            server,
            dry_run: false,
            // The TUI prints a localized diagnosis itself.
            diagnose: false,
        };
        let result = self.launcher.launch_with(options, Some(account));
        match result {
            Ok(0) => {
                let message = if lang == Lang::Chinese {
                    format!("Minecraft {version} 已退出")
                } else {
                    format!("Minecraft {version} exited")
                };
                println!("\n  {message}");
                wait_for_enter(lang);
                Ok(message)
            }
            Ok(code) => {
                let message = if lang == Lang::Chinese {
                    format!("Minecraft {version} 已退出，退出码 {code}")
                } else {
                    format!("Minecraft {version} exited with code {code}")
                };
                println!("\n  {message}");
                if let Some(diagnosis) = crate::diagnose::analyze_instance(&self.game_dir, &version)
                {
                    println!("\n  {}", diagnosis.source);
                    for finding in &diagnosis.findings {
                        println!(
                            "  [{}] {}",
                            finding.severity.label(),
                            finding.title_localized(lang == Lang::Chinese)
                        );
                        if !finding.hint.is_empty() {
                            println!(
                                "        → {}",
                                finding.hint_localized(lang == Lang::Chinese)
                            );
                        }
                    }
                    self.pending_diagnosis = Some(diagnosis);
                }
                wait_for_enter(lang);
                Err(message)
            }
            Err(error) => {
                let message = if lang == Lang::Chinese {
                    format!("启动失败：{error}")
                } else {
                    format!("Launch failed: {error}")
                };
                println!("\n  {message}");
                wait_for_enter(lang);
                Err(message)
            }
        }
    }

    fn perform_login(&mut self, mode: LoginMode) -> Result<String, String> {
        let lang = self.lang();
        if lang == Lang::Chinese {
            println!("\n  Hot-RS-Launcher  ·  Microsoft 登录");
            println!("  按下方提示操作，完成后会回到 TUI。\n");
        } else {
            println!("\n  Hot-RS-Launcher  ·  Microsoft login");
            println!("  Follow the instructions below; the TUI returns afterwards.\n");
        }
        let mut auth = MicrosoftAuth::new();
        let login_error = |e: String| {
            if lang == Lang::Chinese {
                format!("Microsoft 登录失败：{e}")
            } else {
                format!("Microsoft login failed: {e}")
            }
        };
        match mode {
            LoginMode::Browser => auth
                .login(&self.game_dir)
                .map_err(|e| login_error(e.to_string()))?,
            LoginMode::ManualBrowser => auth
                .browser_login(&self.game_dir, true)
                .map_err(|e| login_error(e.to_string()))?,
        };
        let uid = crate::util::format_uuid(&auth.uuid);
        let mut accounts = AccountManager::new(&self.game_dir).map_err(|e| {
            if lang == Lang::Chinese {
                format!("无法加载账号：{e}")
            } else {
                format!("Cannot load accounts: {e}")
            }
        })?;
        accounts
            .set_msa(
                &auth.username,
                &uid,
                &auth.mc_token,
                &auth.refresh_token,
                auth.expires_at,
                &auth.client_id,
            )
            .map_err(|e| {
                if lang == Lang::Chinese {
                    format!("保存凭据失败：{e}")
                } else {
                    format!("Saving credentials failed: {e}")
                }
            })?;
        self.launcher.accounts = accounts;
        if lang == Lang::Chinese {
            println!("\n  [OK] 已登录为 {}", auth.username);
            wait_for_enter(lang);
            Ok(format!("已登录为 {}", auth.username))
        } else {
            println!("\n  [OK] Logged in as {}", auth.username);
            wait_for_enter(lang);
            Ok(format!("Signed in as {}", auth.username))
        }
    }

    pub fn after_suspended(&mut self, task: SuspendTask, result: Result<String, String>) {
        match result {
            Ok(message) => {
                self.log_and_toast(LogLevel::Ok, message);
                if task == SuspendTask::Launch {
                    self.spawn_particles(theme::palette().gold, 26);
                }
            }
            Err(error) if task == SuspendTask::Launch && error.contains("[client]") => {
                self.screen = Screen::Accounts;
                self.log_and_toast(
                    LogLevel::Warn,
                    self.lang().pick(
                        "App changed · m to sign in again",
                        "应用已更换 · 按 m 重新登录",
                    ),
                );
            }
            Err(error)
                if matches!(task, SuspendTask::Login(_) | SuspendTask::Launch)
                    && error.contains("[config]")
                    && !Client::load(&self.game_dir).valid() =>
            {
                self.open_client_setup();
            }
            Err(error)
                if matches!(task, SuspendTask::Login(_))
                    && (error.contains("[input] Cancelled")
                        || error.contains("[poll] Cancelled")) =>
            {
                self.toast(
                    LogLevel::Info,
                    self.lang().pick("Sign-in cancelled", "已取消登录"),
                );
            }
            Err(error) => {
                self.log_and_toast(LogLevel::Error, error);
                if task == SuspendTask::Launch {
                    if let Some(diagnosis) = self.pending_diagnosis.take() {
                        for finding in diagnosis.findings.iter().take(4) {
                            let text = format!(
                                "{} — {}",
                                finding.title_localized(self.lang() == Lang::Chinese),
                                finding.hint_localized(self.lang() == Lang::Chinese)
                            );
                            self.add_log(
                                match finding.severity {
                                    crate::diagnose::Severity::Error => LogLevel::Error,
                                    crate::diagnose::Severity::Warn => LogLevel::Warn,
                                    crate::diagnose::Severity::Info => LogLevel::Info,
                                },
                                text,
                            );
                        }
                        self.toast(
                            LogLevel::Warn,
                            self.lang()
                                .pick("Crash analysis added to Activity", "崩溃诊断已写入活动日志"),
                        );
                    }
                }
            }
        }
        self.refresh_local();
        if matches!(task, SuspendTask::External(_)) {
            if let Some(i) = self
                .current_account()
                .and_then(|account| self.accounts.iter().position(|r| r.key == account.key))
            {
                self.account_sel = i;
                self.account_state.select(Some(i));
            }
        }
    }

    pub fn account_expiry_label(&self, account: &AccountRow) -> String {
        if account.kind == "yggdrasil" {
            return format!(
                "{}: {}",
                self.lang().pick("Bound", "绑定"),
                account.key.trim_start_matches("ygg:")
            );
        }
        let Some(expires) = account.expires_at else {
            return String::new();
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        let remaining = expires - now;
        let lang = self.lang();
        if remaining <= 0.0 {
            return lang.pick("session expired", "会话已过期").into();
        }
        let hours = remaining / 3600.0;
        if lang == Lang::Chinese {
            if hours >= 48.0 {
                format!("会话剩余 ~{:.0} 天", hours / 24.0)
            } else if hours >= 1.0 {
                format!("会话剩余 ~{hours:.0} 小时")
            } else {
                format!("会话剩余 ~{:.0} 分钟", remaining / 60.0)
            }
        } else if hours >= 48.0 {
            format!("session ~{:.0}d", hours / 24.0)
        } else if hours >= 1.0 {
            format!("session ~{hours:.0}h")
        } else {
            format!("session ~{:.0}m", remaining / 60.0)
        }
    }
}

#[derive(Debug)]
enum ModalRequest {
    Confirm(ConfirmAction),
    ConfirmDropImport,
    Input(InputAction, String),
    Pick(PickerKind, String),
    ReloadManifest,
    Login(LoginMode),
    Command(&'static str),
}

fn version_kind_label(lang: Lang, kind: &str) -> String {
    match kind {
        "release" => lang.pick("release", "正式版").to_string(),
        "snapshot" => lang.pick("snapshot", "快照").to_string(),
        other => other.to_string(),
    }
}

struct InstanceField {
    key: &'static str,
    label: &'static str,
    hint: &'static str,
    value: Option<String>,
    action: InputAction,
}

fn instance_fields(marker: &crate::instance::InstanceMarker, lang: Lang) -> [InstanceField; 5] {
    [
        InstanceField {
            key: "java",
            label: lang.pick("Java executable", "Java 可执行文件"),
            hint: lang.pick("Path to Java", "Java 路径"),
            value: marker.java.clone(),
            action: InputAction::InstanceJava,
        },
        InstanceField {
            key: "jvm",
            label: lang.pick("JVM arguments", "JVM 参数"),
            hint: "-Dkey=value",
            value: marker.jvm_args.clone(),
            action: InputAction::InstanceJvm,
        },
        InstanceField {
            key: "gc",
            label: lang.pick("Garbage collector", "垃圾回收器"),
            hint: "g1 / zgc / parallel / serial / none",
            value: marker.gc.clone(),
            action: InputAction::InstanceGc,
        },
        InstanceField {
            key: "width",
            label: lang.pick("Window width", "窗口宽度"),
            hint: "px",
            value: marker.width.map(|n| n.to_string()),
            action: InputAction::InstanceWidth,
        },
        InstanceField {
            key: "height",
            label: lang.pick("Window height", "窗口高度"),
            hint: "px",
            value: marker.height.map(|n| n.to_string()),
            action: InputAction::InstanceHeight,
        },
    ]
}

fn loader_label(id: &str) -> &'static str {
    match id {
        "fabric" => "Fabric",
        "quilt" => "Quilt",
        "forge" => "Forge",
        "neoforge" => "NeoForge",
        _ => "Auto",
    }
}

fn loader_id(label: &str) -> &'static str {
    if label.eq_ignore_ascii_case("Fabric") {
        "fabric"
    } else if label.eq_ignore_ascii_case("Quilt") {
        "quilt"
    } else if label.eq_ignore_ascii_case("Forge") {
        "forge"
    } else if label.eq_ignore_ascii_case("NeoForge") {
        "neoforge"
    } else {
        "auto"
    }
}

fn text_modifier(modifiers: KeyModifiers) -> bool {
    !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

/// Accept either a `java` executable or a JDK/JRE home directory. The result is
/// probed with `java -version` so a typo is rejected while the settings dialog
/// is open instead of when the game fails to start.
fn resolve_java_setting(value: &str, lang: Lang) -> Result<(String, Option<u32>), String> {
    if value.is_empty() {
        return Ok((String::new(), None));
    }
    let path = std::path::PathBuf::from(value);
    let executable = if path.is_dir() {
        let exe = if cfg!(windows) { "java.exe" } else { "java" };
        let candidate = path.join("bin").join(exe);
        if !candidate.is_file() {
            return Err(lang
                .pick(
                    "That directory has no bin/java. Pick the executable or a JDK/JRE folder.",
                    "该目录下没有 bin/java。请选择 java 可执行文件或 JDK/JRE 目录。",
                )
                .to_string());
        }
        candidate
    } else if path.is_file() {
        path
    } else {
        return Err(lang
            .pick("No such file or directory", "文件或目录不存在")
            .to_string());
    };
    let text = executable.to_string_lossy().to_string();
    match crate::java::java_major(&text) {
        Some(major) => Ok((text, Some(major))),
        None => Err(lang
            .pick(
                "That file did not answer 'java -version'; pick a working Java executable.",
                "该文件无法运行 java -version；请选择可用的 Java 可执行文件。",
            )
            .to_string()),
    }
}

fn cycle_preset(presets: &[u32], current: u32, direction: i32) -> u32 {
    let index = presets
        .iter()
        .position(|preset| *preset == current)
        .unwrap_or(0);
    let next = (index as i32 + direction).rem_euclid(presets.len() as i32) as usize;
    presets[next]
}

/// Open a link in the user's browser without blocking the UI thread.
fn open_url(url: &str) {
    let url = url.to_string();
    let _ = std::thread::Builder::new()
        .name("mc-tui-browser".into())
        .spawn(move || {
            let _ = webbrowser::open(&url);
        });
}

/// Open a local directory with the system file manager.
fn open_path(path: &std::path::Path) {
    if let Ok(url) = url::Url::from_file_path(path) {
        open_url(url.as_str());
    }
}

fn wait_for_enter(lang: Lang) {
    if lang == Lang::Chinese {
        print!("\n  按回车返回启动器... ");
    } else {
        print!("\n  Press Enter to return to the launcher... ");
    }
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    println!();
}

pub fn parse_search_hits(value: &serde_json::Value) -> Vec<SearchHit> {
    value["hits"]
        .as_array()
        .map(|hits| {
            hits.iter()
                .filter_map(|hit| {
                    let slug = hit["slug"].as_str()?.to_string();
                    let title = hit["title"].as_str().unwrap_or(slug.as_str()).to_string();
                    let labels: Vec<&str> = hit["categories"]
                        .as_array()
                        .map(|values| values.iter().filter_map(|value| value.as_str()).collect())
                        .unwrap_or_default();
                    let loaders = labels
                        .iter()
                        .filter(|label| {
                            matches!(
                                label.to_ascii_lowercase().as_str(),
                                "iris"
                                    | "optifine"
                                    | "fabric"
                                    | "forge"
                                    | "neoforge"
                                    | "quilt"
                                    | "canvas"
                                    | "vanilla"
                            )
                        })
                        .map(|label| label.to_string())
                        .collect();
                    Some(SearchHit {
                        title,
                        slug,
                        description: hit["description"].as_str().unwrap_or("").to_string(),
                        author: hit["author"].as_str().unwrap_or("unknown").to_string(),
                        downloads: hit["downloads"].as_u64().unwrap_or(0),
                        categories: labels.join(", "),
                        loaders,
                        installed: hit["_installed"].as_bool().unwrap_or(false),
                        installed_version: hit["_installed_version"].as_str().map(String::from),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_remote_versions(
    value: &serde_json::Value,
    installed: &[VersionRow],
) -> Vec<PickerItem> {
    let installed: HashSet<&str> = installed.iter().map(|row| row.id.as_str()).collect();
    let mut versions: Vec<RemoteVersion> = value["versions"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let id = row["id"].as_str()?.to_string();
                    let kind = row["type"].as_str().unwrap_or("release").to_string();
                    let released = row["releaseTime"]
                        .as_str()
                        .or_else(|| row["time"].as_str())
                        .unwrap_or("")
                        .chars()
                        .take(10)
                        .collect();
                    Some(RemoteVersion { id, kind, released })
                })
                .collect()
        })
        .unwrap_or_default();
    versions.sort_by(|a, b| b.released.cmp(&a.released));
    versions
        .into_iter()
        .map(|version| PickerItem {
            id: version.id.clone(),
            label: version.id.clone(),
            meta: format!("released {}", version.released),
            tag: version.kind,
            installed: installed.contains(version.id.as_str()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn launcher(dir: &Path) -> MinecraftLauncher {
        MinecraftLauncher::new(dir, 2).unwrap()
    }

    #[test]
    fn app_starts_with_empty_workspace_without_network() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        assert!(app.versions.is_empty());
        assert!(app.mods.is_empty());
        assert!(app.accounts.is_empty());
        assert_eq!(app.screen, Screen::Dashboard);
        app.tick();
        app.skip_splash();
        assert!(!app.splash_active());
    }

    #[cfg(unix)]
    #[test]
    fn invalid_version_directory_names_are_skipped_without_exiting() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["1.21.4", "CON"] {
            let version = dir.path().join("versions").join(id);
            std::fs::create_dir_all(&version).unwrap();
            std::fs::write(
                version.join(format!("{id}.json")),
                format!(
                    r#"{{"id":"{id}","type":"release","mainClass":"Main","libraries":[],"downloads":{{"client":{{"url":"https://example.org/x"}}}}}}"#
                ),
            )
            .unwrap();
        }
        let (tx, _rx) = jobs::channel();
        let app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        assert_eq!(app.versions.len(), 1);
        assert_eq!(app.versions[0].id, "1.21.4");
        assert!(app
            .logs
            .iter()
            .any(|line| line.text.contains("invalid version")));
    }

    #[test]
    fn requested_version_is_selected_when_installed() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["1.21.4", "1.20.1"] {
            let version = dir.path().join("versions").join(id);
            std::fs::create_dir_all(&version).unwrap();
            std::fs::write(
                version.join(format!("{id}.json")),
                format!(
                    r#"{{"id":"{id}","type":"release","mainClass":"Main","libraries":[],"downloads":{{"client":{{"url":"https://example.org/x"}}}}}}"#
                ),
            )
            .unwrap();
        }
        let (tx, _rx) = jobs::channel();
        let app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                version: Some("1.20.1".into()),
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        assert_eq!(app.settings.active_version.as_deref(), Some("1.20.1"));
    }

    #[test]
    fn loader_preference_only_uses_installed_loaders() {
        let dir = tempfile::tempdir().unwrap();
        let version = dir.path().join("versions/1.21.4");
        std::fs::create_dir_all(&version).unwrap();
        std::fs::write(
            version.join("1.21.4.json"),
            br#"{"id":"1.21.4","type":"release","mainClass":"Main","libraries":[],"downloads":{"client":{"url":"https://example.org/x"}}}"#,
        )
        .unwrap();
        let fabric = dir
            .path()
            .join("libraries/fabric/fabric-profile-1.21.4.json");
        std::fs::create_dir_all(fabric.parent().unwrap()).unwrap();
        std::fs::write(&fabric, b"{}").unwrap();
        let (tx, _rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        assert_eq!(app.settings.active_version.as_deref(), Some("1.21.4"));
        assert_eq!(app.active_loader().as_deref(), Some("Fabric"));
        assert_eq!(app.active_loader_id().as_deref(), Some("fabric"));
        assert!(app.loader_installed("fabric"));
        assert!(!app.loader_installed("forge"));

        app.apply_pick(PickerKind::Loaders, "fabric");
        assert_eq!(app.settings.active_loader.as_deref(), Some("fabric"));
        assert_eq!(app.active_loader().as_deref(), Some("Fabric"));
        assert_eq!(app.active_loader_id().as_deref(), Some("fabric"));
        app.apply_pick(PickerKind::Loaders, "auto");
        assert_eq!(app.settings.active_loader, None);

        app.apply_pick(PickerKind::Loaders, "forge");
        assert!(matches!(app.modal, Some(Modal::Confirm { .. })));

        app.settings.active_loader = Some("neoforge".into());
        app.refresh_local();
        assert_eq!(app.settings.active_loader, None);
    }

    #[test]
    fn malformed_config_is_not_overwritten_until_an_explicit_save() {
        let dir = tempfile::tempdir().unwrap();
        let version = dir.path().join("versions/1.21.4");
        std::fs::create_dir_all(&version).unwrap();
        std::fs::write(
            version.join("1.21.4.json"),
            br#"{"id":"1.21.4","type":"release","mainClass":"Main","libraries":[],"downloads":{"client":{"url":"https://example.org/x"}}}"#,
        )
        .unwrap();
        let config = Settings::path(dir.path());
        std::fs::write(&config, b"broken json").unwrap();
        let (tx, _rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        assert_eq!(std::fs::read(&config).unwrap(), b"broken json");
        assert_eq!(app.settings.active_version.as_deref(), Some("1.21.4"));
        app.save_settings();
        let saved = std::fs::read(&config).unwrap();
        let parsed: Settings = serde_json::from_slice(&saved).unwrap();
        assert_eq!(parsed.active_version.as_deref(), Some("1.21.4"));
    }

    #[test]
    fn explicit_cli_overrides_are_applied_to_settings() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = jobs::channel();
        let app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                ram: Some(6144),
                threads: Some(8),
                java: Some("/opt/java/bin/java".into()),
                width: Some(1600),
                height: Some(900),
                version: None,
                source: Some(SourceMode::BmclApi),
                no_splash: true,
                language: Some("zh".into()),
                reduced_motion: true,
                ux_mode: Some("expert".into()),
                theme: Some("nord".into()),
                max_speed: Some(5 * 1024 * 1024),
                chunked: Some(false),
            },
        );
        assert_eq!(app.lang(), Lang::Chinese);
        assert!(app.settings.reduced_motion);
        assert_eq!(app.settings.ram_mb, 6144);
        assert_eq!(app.settings.threads, 8);
        assert_eq!(app.settings.java, "/opt/java/bin/java");
        assert_eq!(app.settings.width, 1600);
        assert_eq!(app.settings.height, 900);
        assert_eq!(app.settings.source, "bmcl");
        assert_eq!(app.settings.ux_mode, "expert");
        assert_eq!(app.settings.theme, "nord");
        assert_eq!(app.settings.max_speed_bps, 5 * 1024 * 1024);
        assert!(!app.settings.chunked_download);
    }

    #[test]
    fn search_results_and_manifest_parsing_are_tolerant() {
        let hits = parse_search_hits(&serde_json::json!({
            "hits": [
                {"slug": "sodium", "title": "Sodium", "description": "Fast", "author": "jelly", "downloads": 1234, "categories": ["fabric", "optimization"], "project_id": "AABB"},
                {"title": "missing slug"},
            ]
        }));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].slug, "sodium");
        assert_eq!(hits[0].categories, "fabric, optimization");

        let remote = parse_remote_versions(
            &serde_json::json!({"versions": [
                {"id": "1.21.4", "type": "release", "releaseTime": "2024-12-03T10:00:00Z"},
                {"id": "24w01a", "type": "snapshot", "releaseTime": "2024-01-03T10:00:00Z"}
            ]}),
            &[],
        );
        assert_eq!(remote.len(), 2);
        assert_eq!(remote[0].id, "1.21.4");
        assert!(remote[0].label.contains("1.21.4"));
    }

    #[test]
    fn picker_filter_is_case_insensitive_and_bounds_selection() {
        let mut picker = PickerState::new(
            "t",
            "h",
            PickerKind::RemoteVersions,
            vec![
                PickerItem {
                    id: "1.21.4".into(),
                    label: "1.21.4".into(),
                    meta: "release".into(),
                    tag: "release".into(),
                    installed: false,
                },
                PickerItem {
                    id: "1.20.1".into(),
                    label: "1.20.1".into(),
                    meta: "release".into(),
                    tag: "release".into(),
                    installed: true,
                },
            ],
        );
        picker.input.set("1.20");
        picker.refilter();
        assert_eq!(picker.filtered.len(), 1);
        picker.move_selection(10);
        assert_eq!(picker.selected, 0);
        assert_eq!(picker.selected_item().unwrap().id, "1.20.1");
    }

    #[test]
    fn settings_presets_cycle() {
        assert_eq!(cycle_preset(&[0, 10, 20], 10, 1), 20);
        assert_eq!(cycle_preset(&[0, 10, 20], 20, 1), 0);
        assert_eq!(cycle_preset(&[0, 10, 20], 0, -1), 20);
        assert_eq!(cycle_preset(&[0, 10], 99, 1), 10);
    }

    #[test]
    fn shader_install_prompts_for_iris_or_optifine() {
        let dir = tempfile::tempdir().unwrap();
        let version = dir.path().join("versions").join("1.21.4");
        std::fs::create_dir_all(&version).unwrap();
        std::fs::write(
            version.join("1.21.4.json"),
            br#"{"id":"1.21.4","type":"release","mainClass":"Main","libraries":[],"downloads":{"client":{"url":"https://example.org/x"}}}"#,
        )
        .unwrap();
        let profile = dir
            .path()
            .join("libraries")
            .join("fabric")
            .join("fabric-profile-1.21.4.json");
        std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
        std::fs::write(profile, b"{}").unwrap();
        let (tx, _rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        app.settings.active_version = Some("1.21.4".into());
        app.refresh_local();

        app.pending_shader_loader = Some((
            "BSL Shaders".into(),
            ShaderSupport {
                iris: true,
                optifine: false,
            },
        ));
        app.job = Some(JobView::new(9, "install shader"));
        app.finish_job(9, Ok("Installed shader".into()));
        assert!(matches!(
            &app.modal,
            Some(Modal::Confirm {
                action: ConfirmAction::InstallMod { slug, .. },
                ..
            }) if slug == "iris"
        ));

        app.modal = None;
        app.pending_shader_loader = Some((
            "OptiFine Only".into(),
            ShaderSupport {
                iris: false,
                optifine: true,
            },
        ));
        app.job = Some(JobView::new(10, "install shader"));
        app.finish_job(10, Ok("Installed shader".into()));
        assert!(matches!(
            &app.modal,
            Some(Modal::Confirm {
                action: ConfirmAction::Dismiss,
                ..
            })
        ));
    }

    #[test]
    fn java_setting_accepts_executables_and_jdk_folders() {
        assert_eq!(resolve_java_setting("", Lang::English).unwrap().0, "");
        assert!(resolve_java_setting("/definitely/missing/java", Lang::English).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().join("jdk-21");
            std::fs::create_dir_all(home.join("bin")).unwrap();
            let java = home.join("bin").join("java");
            std::fs::write(
                &java,
                "#!/bin/sh\nif [ \"$1\" = '-version' ]; then echo 'openjdk version \"21.0.1\"' >&2; fi\nexit 0\n",
            )
            .unwrap();
            std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o700)).unwrap();

            let (resolved, major) =
                resolve_java_setting(home.to_str().unwrap(), Lang::English).unwrap();
            assert_eq!(resolved, java.to_string_lossy());
            assert_eq!(major, Some(21));

            let (resolved, _) =
                resolve_java_setting(java.to_str().unwrap(), Lang::Chinese).unwrap();
            assert_eq!(resolved, java.to_string_lossy());

            let not_java = home.join("bin").join("readme");
            std::fs::write(&not_java, b"not executable").unwrap();
            assert!(resolve_java_setting(not_java.to_str().unwrap(), Lang::English).is_err());

            let empty_home = dir.path().join("empty-jdk");
            std::fs::create_dir_all(&empty_home).unwrap();
            assert!(resolve_java_setting(empty_home.to_str().unwrap(), Lang::Chinese).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn settings_expose_java_picker_jvm_args_and_gc() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("java").join("java-runtime-gamma");
        std::fs::create_dir_all(home.join("bin")).unwrap();
        let exe = home.join("bin").join("java");
        std::fs::write(
            &exe,
            "#!/bin/sh\nif [ \"$1\" = '-version' ]; then echo 'openjdk version \"21.0.1\"' >&2; fi\nexit 0\n",
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(
            home.join("release"),
            b"IMPLEMENTOR=\"Test Vendor\"\nJAVA_VERSION=\"21.0.1\"\nOS_ARCH=\"x86_64\"\n",
        )
        .unwrap();

        let (tx, _rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );

        app.settings_cursor = 6;
        app.settings_activate();
        let items = match &app.modal {
            Some(Modal::Picker(picker)) => picker.items.clone(),
            _ => panic!("expected the Java picker"),
        };
        assert!(items.iter().any(|item| item.id == "__auto__"));
        assert!(items.iter().any(|item| item.id == "__browse__"));
        let java_id = exe.to_string_lossy().to_string();
        assert!(
            items.iter().any(|item| item.id == java_id),
            "items: {items:?}"
        );

        app.apply_pick(PickerKind::JavaRuntimes, &java_id);
        assert_eq!(app.settings.java, java_id);
        app.apply_pick(PickerKind::JavaRuntimes, "__auto__");
        assert!(app.settings.java.is_empty());

        app.settings_cursor = 7;
        app.settings_activate();
        assert!(matches!(
            app.modal,
            Some(Modal::Input {
                action: InputAction::JvmArgs,
                ..
            })
        ));
        app.apply_input(InputAction::JvmArgs, "-Dfoo=bar -Xss2M")
            .unwrap();
        assert_eq!(app.settings.jvm_arguments(), vec!["-Dfoo=bar", "-Xss2M"]);
        assert!(app
            .apply_input(InputAction::JvmArgs, "'unterminated")
            .is_err());

        app.settings_cursor = 8;
        app.settings_adjust(1);
        assert_eq!(app.settings.gc, "g1");
        app.settings_adjust(1);
        assert_eq!(app.settings.gc, "zgc");
        app.settings_adjust(-1);
        assert_eq!(app.settings.gc, "g1");
    }

    #[test]
    fn versions_screen_renames_and_deletes_instances() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let dir = tempfile::tempdir().unwrap();
        let version = dir.path().join("versions").join("1.21.4");
        std::fs::create_dir_all(&version).unwrap();
        std::fs::write(
            version.join("1.21.4.json"),
            br#"{"id":"1.21.4","type":"release","mainClass":"Main","libraries":[],"downloads":{"client":{"url":"https://example.org/x"}}}"#,
        )
        .unwrap();
        let (tx, rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        assert_eq!(app.versions.len(), 1);
        app.screen = Screen::Versions;
        app.version_sel = 0;

        app.handle_key(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::NONE));
        assert!(matches!(
            app.modal,
            Some(Modal::Input {
                action: InputAction::RenameVersion,
                ..
            })
        ));
        assert!(app
            .apply_input(InputAction::RenameVersion, "../escape")
            .is_err());
        assert!(
            app.rename_source.is_some(),
            "the source instance must survive a validation error"
        );
        app.apply_input(InputAction::RenameVersion, "my-pack")
            .unwrap();
        app.modal = None;
        assert!(dir.path().join("versions/my-pack/my-pack.json").is_file());
        assert_eq!(app.settings.active_version.as_deref(), Some("my-pack"));

        app.refresh_local();
        app.version_sel = 0;
        app.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        let confirmed = match app.modal.take() {
            Some(Modal::Confirm {
                action: ConfirmAction::RemoveVersion(id),
                ..
            }) => id,
            _ => panic!("expected a delete confirmation"),
        };
        app.apply_confirm(ConfirmAction::RemoveVersion(confirmed));
        // Removal runs on a worker thread; drain its events until it finishes.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.tick();
            while let Ok(event) = rx.try_recv() {
                app.handle_backend(event);
            }
            if !dir.path().join("versions/my-pack").exists()
                && app.job.as_ref().is_none_or(|job| job.finished.is_some())
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "background removal did not finish"
            );
        }
        assert!(!dir.path().join("versions/my-pack").exists());
        assert!(app.versions.is_empty());
    }

    #[test]
    fn mod_updates_are_matched_to_installed_jars() {
        let dir = tempfile::tempdir().unwrap();
        let version = dir.path().join("versions").join("1.21.4");
        std::fs::create_dir_all(version.join("mods")).unwrap();
        std::fs::write(
            version.join("1.21.4.json"),
            br#"{"id":"1.21.4","type":"release","mainClass":"Main","libraries":[],"downloads":{"client":{"url":"https://example.org/x"}}}"#,
        )
        .unwrap();
        std::fs::write(version.join("mods").join("sodium.jar"), b"jar").unwrap();
        let (tx, _rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        assert_eq!(app.mods.len(), 1);
        app.mod_updates = vec![crate::update::ModUpdate {
            file: version.join("mods").join("sodium.jar"),
            filename: "sodium-2.jar".into(),
            enabled: true,
            project: "Sodium".into(),
            current: "0.5.0".into(),
            latest: "0.6.0".into(),
            download_url: "https://example.invalid/sodium.jar".into(),
            download_name: "sodium-2.jar".into(),
            download_sha1: None,
        }];
        app.refresh_mods();
        assert_eq!(app.mods[0].update.as_deref(), Some("0.6.0"));
        app.confirm_apply_updates();
        assert!(matches!(
            app.modal,
            Some(Modal::Confirm {
                action: ConfirmAction::ApplyUpdates,
                ..
            })
        ));
    }

    #[test]
    fn switching_active_version_clears_stale_updates_and_refreshes_content() {
        let dir = tempfile::tempdir().unwrap();
        for id in ["1.20.1", "1.21.4"] {
            let vdir = dir.path().join("versions").join(id);
            std::fs::create_dir_all(vdir.join("mods")).unwrap();
            std::fs::create_dir_all(vdir.join("resourcepacks")).unwrap();
            std::fs::write(
                vdir.join(format!("{id}.json")),
                format!(
                    r#"{{"id":"{id}","type":"release","mainClass":"Main","libraries":[],"downloads":{{"client":{{"url":"https://example.org/x"}}}}}}"#
                ),
            )
            .unwrap();
        }
        // Put a resource pack only in 1.20.1 so switching detects content refresh.
        let rp = dir.path().join("versions/1.20.1/resourcepacks/only-1201");
        std::fs::create_dir_all(&rp).unwrap();
        std::fs::write(
            rp.join("pack.mcmeta"),
            br#"{"pack":{"pack_format":15,"description":"1.20.1 pack"}}"#,
        )
        .unwrap();

        let (tx, _rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                version: Some("1.21.4".into()),
                ..Bootstrap::default()
            },
        );
        assert!(app.resourcepacks.is_empty());
        app.mod_updates.push(crate::update::ModUpdate {
            file: dir.path().join("versions/1.21.4/mods/a.jar"),
            filename: "a.jar".into(),
            enabled: true,
            project: "A".into(),
            current: "1.0".into(),
            latest: "2.0".into(),
            download_url: "https://example.invalid/a.jar".into(),
            download_name: "a-2.jar".into(),
            download_sha1: None,
        });

        app.mods_filter.insert_str("old");
        app.screen = Screen::Versions;
        app.version_sel = 1;
        app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE));
        assert_eq!(app.screen, Screen::Content);
        assert!(app.mods_filter.value().is_empty());
        assert_eq!(
            crate::selection::active(dir.path()).unwrap().as_deref(),
            Some("1.20.1")
        );
        app.version_sel = 0;
        app.handle_key(KeyEvent::new(KeyCode::F(7), KeyModifiers::NONE));
        assert_eq!(app.config_target.as_deref(), Some("1.20.1"));
        app.modal = None;
        assert!(app.apply_input(InputAction::InstanceWidth, "0").is_err());
        assert!(app.apply_input(InputAction::InstanceGc, "invalid").is_err());
        app.apply_input(InputAction::InstanceGc, "g1").unwrap();
        app.apply_input(InputAction::InstanceWidth, "1280").unwrap();
        app.apply_input(InputAction::InstanceJvm, "-Dfoo=bar")
            .unwrap();
        let manager = InstanceManager::new(dir.path());
        let cfg = manager.read_config("1.20.1");
        assert_eq!(cfg.width, Some(1280));
        assert_eq!(cfg.gc.as_deref(), Some("g1"));
        assert_eq!(cfg.jvm_args.as_deref(), Some("-Dfoo=bar"));
        assert!(manager.read_config("1.21.4").width.is_none());
        app.handle_key(KeyEvent::new(KeyCode::F(8), KeyModifiers::NONE));
        assert_eq!(app.option_target_version.as_deref(), Some("1.20.1"));
        app.modal = None;

        assert!(
            app.mod_updates.is_empty(),
            "stale mod_updates must be cleared"
        );
        assert_eq!(app.resourcepacks.len(), 1);
        assert_eq!(app.resourcepacks[0].file, "only-1201");
        std::fs::remove_dir_all(dir.path().join("versions/1.20.1")).unwrap();
        app.refresh_local();
        app.refresh_local();
        assert!(app.settings.active_version.is_none());
        assert!(app.resourcepacks.is_empty());
    }

    #[test]
    fn instance_server_validation_and_game_options_picker_work() {
        let dir = tempfile::tempdir().unwrap();
        let vdir = dir.path().join("versions/1.21.4");
        std::fs::create_dir_all(&vdir).unwrap();
        std::fs::write(
            vdir.join("1.21.4.json"),
            br#"{"id":"1.21.4","type":"release","mainClass":"Main","libraries":[],"downloads":{"client":{"url":"https://example.org/x"}}}"#,
        )
        .unwrap();
        let (tx, _rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        app.config_target = Some("1.21.4".into());
        assert!(app
            .apply_input(InputAction::InstanceServer, "bad server name")
            .is_err());
        assert!(app
            .apply_input(InputAction::InstanceServer, "play.example.org:99999")
            .is_err());
        app.apply_input(InputAction::InstanceServer, "play.example.org:25565")
            .unwrap();
        assert_eq!(
            app.versions[0].server.as_deref(),
            Some("play.example.org:25565")
        );

        // Game options picker applies presets and toggles cleanly.
        app.open_game_options_picker();
        assert!(matches!(
            app.modal,
            Some(Modal::Picker(ref p)) if p.kind == PickerKind::GameOptions
        ));
        app.modal = None;
        app.apply_pick(PickerKind::GameOptions, "preset:performance");
        app.apply_pick(PickerKind::GameOptions, "toggle:fullscreen");
        let opts = crate::content::ContentManager::new(dir.path())
            .read_game_options("1.21.4")
            .unwrap();
        assert_eq!(opts.get("renderDistance").map(String::as_str), Some("8"));
        assert_eq!(opts.get("fullscreen").map(String::as_str), Some("true"));
    }

    #[test]
    fn inline_filters_bulk_mods_and_log_export_work() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let dir = tempfile::tempdir().unwrap();
        let vdir = dir.path().join("versions/1.21.4");
        std::fs::create_dir_all(vdir.join("mods")).unwrap();
        std::fs::write(
            vdir.join("1.21.4.json"),
            br#"{"id":"1.21.4","type":"release","mainClass":"Main","libraries":[],"downloads":{"client":{"url":"https://example.org/x"}}}"#,
        )
        .unwrap();
        // Write a real Fabric mod JAR with metadata and a second plain JAR.
        {
            use std::io::Write;
            let file = std::fs::File::create(vdir.join("mods/sodium-0.6.jar")).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("fabric.mod.json", zip::write::FileOptions::default())
                .unwrap();
            zip.write_all(
                br#"{"id":"sodium","name":"Sodium","version":"0.6.0","authors":["jellysquid3"],"description":"Fast renderer"}"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }
        std::fs::write(vdir.join("mods/lithium.jar.disabled"), b"dummy").unwrap();

        let (tx, _rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        assert_eq!(app.mods.len(), 2);
        let sodium = app
            .mods
            .iter()
            .find(|m| m.file == "sodium-0.6.jar")
            .unwrap();
        assert_eq!(
            sodium.meta.as_ref().and_then(|m| m.name.as_deref()),
            Some("Sodium")
        );
        assert_eq!(
            sodium.meta.as_ref().and_then(|m| m.loader.as_deref()),
            Some("Fabric")
        );

        // Inline filter by author matches only Sodium.
        app.screen = Screen::Mods;
        app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
        assert!(app.mods_filtering);
        for ch in "jellysquid".chars() {
            app.handle_key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert_eq!(app.filtered_mod_indices().len(), 1);
        assert_eq!(app.selected_mod().unwrap().file, "sodium-0.6.jar");
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.mods_filtering);
        assert_eq!(app.filtered_mod_indices().len(), 2);

        // Bulk enable all mods enables lithium.jar.disabled.
        app.apply_confirm(ConfirmAction::SetAllMods(true));
        assert!(app.mods.iter().all(|m| m.enabled));

        // Logs level filtering & file export.
        app.add_log(LogLevel::Warn, "low memory warning");
        app.add_log(LogLevel::Error, "fatal mixin crash");
        app.screen = Screen::Logs;
        app.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE));
        assert_eq!(app.log_min_level, 1);
        assert!(app
            .filtered_log_indices()
            .iter()
            .all(|&i| matches!(app.logs[i].level, LogLevel::Warn | LogLevel::Error)));
        app.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE));
        assert_eq!(app.log_min_level, 2);
        assert_eq!(app.filtered_log_indices().len(), 1);
        app.handle_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE));
        let exported = std::fs::read_to_string(dir.path().join("launcher_activity.log")).unwrap();
        assert!(exported.contains("[ERR] fatal mixin crash"), "{exported}");
    }

    #[test]
    fn resource_detail_page_filters_drilldown_and_exact_version_install() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use std::collections::HashMap;

        let dir = tempfile::tempdir().unwrap();
        let vdir = dir.path().join("versions/1.21.4");
        std::fs::create_dir_all(vdir.join("mods")).unwrap();
        std::fs::write(
            vdir.join("1.21.4.json"),
            br#"{"id":"1.21.4","type":"release","mainClass":"Main","libraries":[],"downloads":{"client":{"url":"https://example.org/x"}}}"#,
        )
        .unwrap();

        let (tx, _rx) = jobs::channel();
        let mut app = App::new(
            launcher(dir.path()),
            tx,
            Bootstrap {
                no_splash: true,
                ..Bootstrap::default()
            },
        );
        app.settings.active_version = Some("1.21.4".into());
        app.settings.active_loader = Some("fabric".into());

        // Open Discover and switch resource kind tabs (Mods -> ResourcePacks -> Shaders -> DataPacks -> Modpacks).
        app.open_discover(DiscoverKind::Mods);
        assert!(app.search.open);
        assert_eq!(app.search.kind, DiscoverKind::Mods);
        app.switch_discover_kind(DiscoverKind::DataPacks);
        assert_eq!(app.search.kind, DiscoverKind::DataPacks);
        app.switch_discover_kind(DiscoverKind::Modpacks);
        assert_eq!(app.search.kind, DiscoverKind::Modpacks);
        app.switch_discover_kind(DiscoverKind::Mods);

        // Populate search results and press Enter to enter the Project Detail Page.
        app.search.focus = SearchFocus::Results;
        app.search.results = vec![SearchHit {
            slug: "sodium".into(),
            title: "Sodium".into(),
            author: "jellysquid3".into(),
            description: "Modern rendering engine".into(),
            downloads: 12_000_000,
            categories: "optimization".into(),
            loaders: vec!["fabric".into(), "neoforge".into()],
            installed: false,
            installed_version: None,
        }];
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.search.detail.open);
        assert_eq!(app.search.detail.slug, "sodium");
        let req_id = app.search.detail.request;

        // Build a realistic ProjectDetail with multiple versions & dependencies.
        let project = serde_json::json!({
            "id": "AANobbMI",
            "slug": "sodium",
            "project_type": "mod",
            "title": "Sodium",
            "description": "Fast rendering engine",
            "downloads": 12_000_000,
            "followers": 95_000,
            "license": { "id": "LGPL-3.0" },
            "client_side": "required",
            "server_side": "unsupported"
        });
        let versions = vec![
            serde_json::json!({
                "id": "v-beta",
                "name": "Sodium 0.6.1-beta.1",
                "version_number": "0.6.1-beta.1+mc1.21.4",
                "version_type": "beta",
                "date_published": "2025-03-01T10:00:00Z",
                "downloads": 5000,
                "game_versions": ["1.21.4"],
                "loaders": ["fabric"],
                "files": [{ "filename": "sodium-beta.jar", "size": 900_000, "primary": true }],
                "dependencies": [{ "project_id": "P7dR8mSH", "dependency_type": "required" }]
            }),
            serde_json::json!({
                "id": "v-rec",
                "name": "Sodium 0.6.0",
                "version_number": "0.6.0+mc1.21.4",
                "version_type": "release",
                "date_published": "2025-02-20T10:00:00Z",
                "downloads": 250_000,
                "game_versions": ["1.21.4"],
                "loaders": ["fabric"],
                "files": [{ "filename": "sodium-0.6.0.jar", "size": 1_048_576, "primary": true }],
                "dependencies": [
                    { "project_id": "P7dR8mSH", "dependency_type": "required" },
                    { "project_id": "mOgUt4GM", "dependency_type": "optional" }
                ],
                "changelog": "- Faster chunk rebuilds\n- Fixed shadow artifacts"
            }),
            serde_json::json!({
                "id": "v-neoforge",
                "name": "Sodium NeoForge",
                "version_number": "0.6.0-neoforge",
                "version_type": "release",
                "date_published": "2025-02-21T10:00:00Z",
                "downloads": 80_000,
                "game_versions": ["1.21.4"],
                "loaders": ["neoforge"],
                "files": [{ "filename": "sodium-nf.jar", "size": 1_100_000, "primary": true }],
                "dependencies": []
            }),
            serde_json::json!({
                "id": "v-old",
                "name": "Sodium 0.5.8",
                "version_number": "0.5.8+mc1.20.4",
                "version_type": "release",
                "date_published": "2024-06-01T10:00:00Z",
                "downloads": 900_000,
                "game_versions": ["1.20.4"],
                "loaders": ["fabric"],
                "files": [{ "filename": "sodium-0.5.8.jar", "size": 850_000, "primary": true }],
                "dependencies": []
            }),
        ];
        let mut dep_meta = HashMap::new();
        dep_meta.insert(
            "P7dR8mSH".into(),
            serde_json::json!({ "id": "P7dR8mSH", "slug": "fabric-api", "title": "Fabric API" }),
        );
        dep_meta.insert(
            "mOgUt4GM".into(),
            serde_json::json!({ "id": "mOgUt4GM", "slug": "modmenu", "title": "Mod Menu" }),
        );
        let installed = HashMap::new();
        let detail = crate::discover::build_project_detail(
            &project,
            &versions,
            &dep_meta,
            &installed,
            Some("1.21.4"),
            Some("fabric"),
            crate::content::ShaderLoaderStatus::default(),
        );

        app.handle_backend(BackendEvent::ProjectDetail {
            request: req_id,
            slug: "sodium".into(),
            result: Ok(Box::new(detail)),
        });

        // Compatible-only defaults on and focuses the ★ recommended stable release.
        assert!(app.search.detail.compatible_only);
        assert_eq!(app.search.detail.filtered_indices().len(), 2);
        assert_eq!(app.search.detail.selected_version().unwrap().id, "v-rec");

        // Channel filter (`c`) switches to Release-only -> hides beta.
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        assert_eq!(app.search.detail.filtered_indices().len(), 1);
        assert_eq!(app.search.detail.selected_version().unwrap().id, "v-rec");
        // Cycle back to All channels (Release -> BetaAndUp -> All).
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));

        // Toggle `a` (show all versions) -> exposes NeoForge and 1.20.4 builds too.
        app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        assert!(!app.search.detail.compatible_only);
        assert_eq!(app.search.detail.filtered_indices().len(), 4);

        // Move selection to second row (beta) and press Enter -> Confirm modal holds exact version_id.
        app.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        let chosen_id = app.search.detail.selected_version().unwrap().id.clone();
        assert_eq!(chosen_id, "v-beta");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        match app.modal.take() {
            Some(Modal::Confirm {
                action:
                    ConfirmAction::InstallMod {
                        slug, version_id, ..
                    },
                ..
            }) => {
                assert_eq!(slug, "sodium");
                assert_eq!(version_id.as_deref(), Some("v-beta"));
            }
            _ => panic!("expected InstallMod confirm with v-beta"),
        }

        // Pressing `R` always targets the ★ smart-recommended version (`v-rec`).
        app.handle_key(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT));
        match app.modal.take() {
            Some(Modal::Confirm {
                action: ConfirmAction::InstallMod { version_id, .. },
                ..
            }) => {
                assert_eq!(version_id.as_deref(), Some("v-rec"));
            }
            _ => panic!("expected InstallMod confirm with v-rec"),
        }

        // Select v-rec again, cycle dependency focus (`d`) to Mod Menu, drill down (`g`), then pop (`Esc`).
        app.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(app.search.detail.selected_version().unwrap().id, "v-rec");
        app.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE));
        assert_eq!(app.search.detail.dep_cursor, 1);
        app.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
        assert_eq!(app.search.detail.slug, "modmenu");
        assert_eq!(app.search.detail.history.len(), 1);
        assert_eq!(app.search.detail.history[0].0, "sodium");

        // First Esc pops back to sodium; second Esc exits detail back to search results.
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.search.detail.open);
        assert_eq!(app.search.detail.slug, "sodium");
        assert!(app.search.detail.history.is_empty());
        app.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(!app.search.detail.open);
        assert!(app.search.open);
    }
}
