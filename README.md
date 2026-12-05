<p align="center">
  <img src="icon.png" alt="Hot-RS-Launcher 图标" width="140" />
</p>

# Hot-RS-Launcher

Rust 编写的纯终端（**CLI-ONLY**）Minecraft 启动器。支持 Microsoft / 离线账号、按 Minecraft 版本隔离游戏目录、**Fabric / Quilt / Forge / NeoForge**、**分片并行 HTTP Range 与流式 SHA-1 下载引擎**、**实例独立配置覆盖与游玩统计**、**镜像测速 (`speedtest`) 与原生服务器状态探测 (`ping`)**、**交互式 CLI 引导向导 (`wizard`)**、Java 运行时管理、实例重命名/复制/删除、Modrinth 模组/资源包/光影包浏览与下载、优化模组推荐安装、模组更新、.mrpack 整合包并行导入导出、崩溃诊断、存档与资源包管理，以及备份恢复。还提供环境自检（含物理内存智能推荐）、缓存清理、实例修复和 shell 补全。内置可选的现代化全屏终端前端 `hot-rs-launcher tui`（5 套配色主题、3 种体验模式、全局命令面板 `Ctrl+P` / `:`、内置工具与维护中心），坚持 **CLI-ONLY** 原则，绝不引入 GUI。

> 离线账号不提供正版认证，不能进入要求正版认证的服务器。Microsoft 登录需要拥有 Minecraft Java Edition 的账号。

- 作者：Hotsteel2901
- GitHub：<https://github.com/Hotsteel2901/mc_rs_cli_launcher>
- Codeberg：<https://codeberg.org/hotsteel/mc_rs_cli_launcher>

两个平台上的仓库同名（`mc_rs_cli_launcher`），issue / PR 任选其一即可。运行 `hot-rs-launcher --about` 或 TUI 的「关于」页也能看到这些信息。

## 构建

安装当前 stable Rust 工具链后：

```sh
cargo build --locked --release
./target/release/hot-rs-launcher --help
./target/release/hot-rs-launcher --launcher-version
./target/release/hot-rs-launcher --about
```

Windows 使用 `target\release\hot-rs-launcher.exe`。Java 会按版本元数据查找，启动游戏时可尝试下载 Mojang runtime；推荐事先安装适合该 Minecraft 版本的 Java，或通过 `--java` 指定。Forge / NeoForge 安装器需要已安装的 Java。

## 快速开始

```sh
# 首次使用可运行交互式 CLI 引导向导（纯终端，无需 TUI）
hot-rs-launcher wizard --dir ./minecraft

# 所有命令使用相同的 --dir；相对路径和带空格的路径均可
hot-rs-launcher offline Steve --dir ./minecraft
hot-rs-launcher download -v 1.21.4 --dir ./minecraft
hot-rs-launcher play -v 1.21.4 --ram 4G --dir ./minecraft

# 可选的现代化全屏终端界面（同一二进制，支持体验模式与配色主题）
hot-rs-launcher tui --dir ./minecraft
hot-rs-launcher tui --mode guided --theme catppuccin --dir ./minecraft

# 实例独立配置覆盖（保存在 versions/<id>/instance.json）
hot-rs-launcher config -v 1.21.4 --ram 6G --gc zgc --fullscreen --server play.example.com
hot-rs-launcher config -v 1.21.4 --json
hot-rs-launcher config -v 1.21.4 --reset

# 镜像测速、服务器书签与状态探测（原生 SLP 协议）
hot-rs-launcher speedtest
hot-rs-launcher ping mc.hypixel.net --json
hot-rs-launcher add-server play.example.org --name "生存服"
hot-rs-launcher servers --ping --json

# 实例日志、options.txt 预设、模组元信息与磁盘统计
hot-rs-launcher logs -v 1.21.4 --lines 80 --errors --filter Mixin
hot-rs-launcher logs -v 1.21.4 --follow
hot-rs-launcher options -v 1.21.4 --preset performance renderDistance=12
hot-rs-launcher list-mods -v 1.21.4 --detail --json
hot-rs-launcher disable-mod -v 1.21.4 --all
hot-rs-launcher stats --json

# Microsoft 账号
hot-rs-launcher login --dir ./minecraft
hot-rs-launcher login --device-code --dir ./minecraft
hot-rs-launcher accounts --dir ./minecraft
hot-rs-launcher logout --dir ./minecraft

# Java、实例与整合包
hot-rs-launcher list-java --dir ./minecraft
hot-rs-launcher install-java --java-major 21 --dir ./minecraft
hot-rs-launcher rename-version -v 1.21.4 --name my-pack --dir ./minecraft
hot-rs-launcher export-modpack -v my-pack -o my-pack.mrpack --dir ./minecraft
# 整合包导入（.mrpack 与传统 .zip）及拖放资产自动识别
hot-rs-launcher import-modpack ./BMC4-FORGE-1.20.1-v63-HF.zip --install-loader --dir ./minecraft
hot-rs-launcher import ./pack.zip ./sodium.jar ./shader.zip -v 1.20.1 --enable --dir ./minecraft
hot-rs-launcher import ./BMC4-FORGE-1.20.1-v63-HF.zip --dry-run --json --dir ./minecraft

# 存档与资源包
hot-rs-launcher list-saves -v 1.21.4 --dir ./minecraft
hot-rs-launcher backup-save 'My World' -v 1.21.4 --dir ./minecraft
hot-rs-launcher list-resourcepacks -v 1.21.4 --dir ./minecraft

# 浏览与下载资源包、光影包、优化模组
hot-rs-launcher search --browse -v 1.21.4 --dir ./minecraft
hot-rs-launcher search-resourcepacks -v 1.21.4 --dir ./minecraft
hot-rs-launcher search-shaders -v 1.21.4 --dir ./minecraft
hot-rs-launcher optimize-mods -v 1.21.4 --limit 8 --dir ./minecraft

# 自检、清理与修复
hot-rs-launcher doctor --dir ./minecraft
hot-rs-launcher prune --dir ./minecraft            # 只预览
hot-rs-launcher prune --yes --dir ./minecraft      # 真正删除未引用缓存
hot-rs-launcher repair --dir ./minecraft --deep    # 校验并重下损坏文件
hot-rs-launcher completions fish > ~/.config/fish/completions/hot-rs-launcher.fish
```

默认目录是可执行文件所在目录下的 `minecraft/`。`-v` / `--version` 指 **Minecraft 版本**；启动器版本使用 `--launcher-version`。`latest` 和 `latest-snapshot` 分别解析最新正式版和快照版。省略命令等同 `play`。

## TUI 前端（可选 · 现代化 CLI-ONLY 重设计）

```sh
hot-rs-launcher tui
hot-rs-launcher tui --mode guided --theme emerald     # 引导模式 / 翡翠深灰
hot-rs-launcher tui --mode expert --theme tokyo       # 专家模式 / Tokyo Night（自动跳过开场）
```

同一个 CLI 二进制里的现代化键盘/鼠标驱动全屏界面：

- **三种用户体验模式（`--mode` 或设置/命令面板切换）**：
  - `guided`（引导模式）：Dashboard 显示 4 步交互式新手引导清单（账号 → 版本 → 加载器 → 启动）与友好提示；
  - `standard`（标准模式）：清爽均衡的启动台、4 张状态卡、物理内存使用条与快捷操作栏；
  - `expert`（专家模式）：自动跳过开场动画，直接展示高密度遥测卡片与实时等效 CLI 命令栏（`$ hot-rs-launcher play ...`）。
- **五套现代配色主题（`--theme` 或即时切换）**：`emerald`（翡翠深灰）、`catppuccin`（Catppuccin Mocha）、`tokyo`（Tokyo Night）、`nord`（北欧冰蓝）、`classic`（经典暗色）。
- **全局命令面板（`Ctrl+P` 或 `:`）**：在任意界面模糊搜索并执行启动、下载、切主题/模式/语言、镜像测速、环境诊断、修复、缓存清理、Java 安装、服务器测速、查看游戏日志、磁盘统计、编辑 `options.txt`、批量启停模组、导出活动日志等 35+ 项操作。
- **全新工具与维护中心（`9` 直达）**：内置环境自检（`Doctor`）、官方/BMCLAPI 镜像测速对比与一键应用（`Speedtest`）、快速/深度 SHA-1 修复（`Repair`）、冗余缓存只读预览与确认清理（`Prune`）、崩溃日志分析（`Diagnose`）、Java 21/17 一键安装、**服务器书签与并发 SLP 测速（`S`）**、**实例游戏日志查看器（`L`）**与**工作区磁盘占用/游玩统计（`u`）**。
- **响应式排版、CJK 对齐与本地即时筛选**：窄终端（`<76` 列）自动将双栏视图切换为上下堆叠，所有列表使用终端显示宽度对齐汉字与表情；版本页（`f`）、模组页（`f`）与活动日志页（`/`、`e` 切换级别、`w` 导出）支持即时过滤；模组详情解析 JAR 内置元数据（名称/ID/版本/作者/简介），支持 `E`/`D` 批量启停；版本页支持 `o` 编辑 `options.txt` 与一键性能/均衡/画质预设。
- **升级下载遥测面板**：实时展示阶段步进器、跨阶段平滑进度条、字节进度/文件计数、实时速度与 ETA、活跃并发数、镜像来源与 `CHUNKED` 分片标签、重试次数及实时吞吐 Sparkline。
- **实例与生态管理**：版本页支持 `K` 编辑实例独立配置（RAM/自动进服/全屏/备注）、`I` 导入 `.mrpack` 或传统 `.zip` 整合包、`B` 备份实例，展示游玩时长与启动次数，完整支持 **Quilt**；设置页按 `a` 可按物理内存一键应用推荐 `-Xmx`。
- **全局终端拖放导入资产（CLI-ONLY）**：直接从桌面文件管理器将单个或多个文件（传统 `.zip` 整合包、`.mrpack`、`.jar` 模组、世界存档、资源包、光影包、数据包、实例备份）拖放到 TUI 终端窗口，即可通过 Bracketed Paste 自动解析路径（兼容单/双引号、反斜杠转义与 UTF-8 `file://` URI）、自动识别资产类型与元数据，弹出拖放导入确认框一键导入（整合包可自动安装加载器，资源包/光影包可自动启用）。
- **安全与边界不变**：非 TTY 或 `TERM=dumb` 立即报错不挂起；退出/错误/panic 始终恢复终端；空闲 2 秒后冻结动画省流；完整按键表、主题与架构说明见 **[docs/TUI.md](docs/TUI.md)**。

TUI 是可选的便利层：所有自动化、脚本与服务器场景都可以继续只使用下面的 CLI 命令。

### 账号安全

- JSON 只保存用户名、UUID、账号类型和到期时间。Microsoft 访问/刷新令牌优先保存在操作系统钥匙串中，并按游戏目录区分；令牌从不以明文写入磁盘。
- 钥匙串服务名已随改名切换为 `hot-rs-launcher`；升级后首次读取会自动把旧 `mc-launcher` 条目迁移过来，`logout` 会同时清理两个名字，不需要重新登录。
- Linux 桌面需要可用且已解锁的 Secret Service / 系统钥匙串。若钥匙串不可用（例如无 D-Bus 的无头环境），启动器会询问是否改用本地加密文件存储：
  - 交互式终端中会显示 `[y/N]` 提示，仅在回答 `y`/`yes` 后才启用；之后该游戏目录会记住此选择（下次直接使用，不再询问）。
  - 非交互环境请设置 `MC_LAUNCHER_ALLOW_FILE_STORE=1` 表示同意、`=0` 表示拒绝；未设置且非交互时不会回退，并给出明确错误。
  - 本地回退把令牌写入 `launcher_secrets.enc`，用随机密钥 `launcher_secrets.key`（权限 0600）做加密+完整性校验。由于密钥与密文放在一起，其安全性弱于系统钥匙串，仅用于无法使用钥匙串的机器。删除 `launcher_secrets.key` 即可回到“仅使用系统钥匙串”的行为。
- `logout` 总是清除本地账号元数据，即使钥匙串不可访问也一样；此时会打印警告，提示手动删除残留的钥匙串条目。登出不会为了删除而创建本地密钥/同意文件。
- 旧版明文账号文件会在读取时迁移；安全存储写入失败时保留原文件并报错，不静默丢失账号，也不写回明文。迁移前存在的备份仍可能包含敏感信息，请自行妥善保管。
- `logout` 清理本启动器本地记录与相应钥匙串条目，不等于在 Microsoft 服务端撤销授权。
- 浏览器登录校验返回地址和随机 OAuth `state`。不要分享回调 URL、设备验证码或账号文件。
- 可用 `MC_LAUNCHER_CLIENT_ID` 配置自己的 Microsoft 公共客户端应用 ID。应用需获准访问相应 Xbox/Minecraft API；内置历史客户端 ID 的可用性由 Microsoft 决定，设备码流程还要求应用允许 public-client/device flow。自动测试不验证真实账号授权。

> 兼容性说明：`MC_LAUNCHER_*` 环境变量和 `launcher_accounts.json` / `launcher_tui.json` / `launcher_secrets.*` 文件名保持不变，升级不需要迁移游戏目录。

### 下载与缓存（极致优化引擎）

```sh
hot-rs-launcher download -v 1.21.4 --threads 16 --official
hot-rs-launcher download -v 1.21.4 --bmcl --max-speed 20M
hot-rs-launcher download -v 1.21.4 --no-chunked --no-assets
hot-rs-launcher speedtest --json
```

参考 HMCL / PCL2 的多线程与多源调度理念，从零实现为纯 Rust 零新依赖的 CLI/TUI 共用下载引擎：

- **流式内联 SHA-1 校验**：边下载边通过 `BufWriter` 增量计算 SHA-1，避免下载完再把数百 MB 文件读回磁盘校验一次，零额外 I/O。
- **大文件多线程 HTTP Range 分片并发**：超过 4 MiB 且源站支持 `Accept-Ranges: bytes` 时，自动切分至多 6 路并发 Range 分片定位写入（Unix `write_all_at` / Windows `seek_write`），再统一校验 SHA-1 与原子落盘；可用 `--no-chunked` 关闭。
- **断流 Range 续传重试**：单流传输中途断线时，重试携带 `Range: bytes=<已下>-` 续传已写入数据并校验 `206 Partial Content`。
- **源健康跟踪与熔断器**：实时统计 Mojang Official 与 BMCLAPI 的 EWMA 吞吐与连续错误次数，遇到 429/5xx 自动短时熔断降权并切换健康源；扩展映射覆盖 `maven.neoforged.net` 与 `files.minecraftforge.net`。
- **统一批量调度器（LPT + AIMD 自适应并发）**：客户端库、资源对象、Fabric/Quilt 加载器库、Mojang Java 运行时与 `.mrpack` 整合包文件全部走统一 `download_batch`——先并行过滤缓存、按文件大小降序（LPT）消除尾部拖尾、AIMD 遇限流自动降并发并平滑恢复、末尾翻转镜像源对拖尾失败项兜底重试。
- **全局平滑限速**：`--max-speed`（支持 `5M`、`500K`、`10MB` 等）在所有工作线程间共享令牌桶限速；CLI 下使用 `indicatif` 显示速度/字节/ETA 进度条，TUI 下以批量事件驱动顶部进度条与 Sparkline。
- **安全不变**：所有下载均写同目录临时文件、校验完整长度与 SHA-1（无摘要的 JAR/JSON 检查结构）后再原子替换；校验缓存 `.launcher_verify.json` 可通过 `MC_LAUNCHER_NO_VERIFY_CACHE=1` 关闭。代理支持 `--proxy` 及 `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`。

### 加载器和模组

```sh
hot-rs-launcher install-fabric -v 1.21.4
hot-rs-launcher install-quilt -v 1.21.4
hot-rs-launcher install-forge -v 1.20.1 --java /path/to/java
hot-rs-launcher install-neoforge -v 1.21.4
hot-rs-launcher play -v 1.21.4 --fabric --ram 4G --width 1280 --height 720
hot-rs-launcher play -v 1.21.4 --quilt

hot-rs-launcher search sodium --loader fabric -v 1.21.4
hot-rs-launcher search-more sodium
hot-rs-launcher install-mod sodium --loader fabric -v 1.21.4
hot-rs-launcher list-mods -v 1.21.4 [--detail] [--json]
hot-rs-launcher disable-mod sodium.jar -v 1.21.4
hot-rs-launcher disable-mod -v 1.21.4 --all
hot-rs-launcher enable-mod sodium.jar.disabled -v 1.21.4
hot-rs-launcher enable-mod -v 1.21.4 --all
hot-rs-launcher uninstall-mod sodium.jar -v 1.21.4
```

可用 `--loader-version` / `--mod-version` 指定加载器/模组版本。`--fabric`、`--quilt`、`--forge`、`--neoforge`、`--loader` 互斥。没有显式选择时，按自动检测顺序（Fabric → Quilt → NeoForge → Forge）选择已安装加载器。模组识别同时支持 `fabric.mod.json`、`quilt.mod.json`、`mods.toml`、`neoforge.mods.toml` 与 `mcmod.info`。

Forge 和 NeoForge 执行官方安装器及其 processors，不再把“只解压 JAR”当作完整安装。旧式不含 `version.json` 的安装器不支持。旧版启动器保存的 Forge/NeoForge profile 需要重新运行相应安装命令，避免继续复用不完整安装。模组依赖会显示提示，必需依赖可交互确认安装；目前不是完整的依赖冲突求解器。安装模组或执行加载器安装器意味着运行第三方代码，仅使用可信项目。

禁用/启用/卸载优先匹配完整文件名；模糊查询必须唯一，歧义时不修改任何文件；不会覆盖已有目标。`list-mods` 不会创建空目录。

## Java 管理

```sh
hot-rs-launcher list-java                 # 已安装的 JDK/JRE（版本、厂商、来源）
hot-rs-launcher list-java -v 1.21.4       # 标注该版本推荐的 Java
hot-rs-launcher install-java --java-major 21
hot-rs-launcher play -v 1.21.4 --java /path/to/java
```

- `list-java` 读取每个 JDK 的 `release` 文件（必要时回退到 `java -version`），并区分 `JAVA_HOME`、`PATH`、系统扫描和 `<game_dir>/java` 下的 Mojang runtime。`-v` 会按该版本的 `javaVersion.majorVersion` 标出推荐项。
- `install-java` 从 Mojang 的 runtime 索引中选择覆盖该主版本的最新组件，下载到 `<game_dir>/java/`，校验 SHA-1 后可直接用于启动；重复执行会复用已安装的运行时。
- 启动时优先选择与版本要求精确匹配的本机 JDK，其次才下载 Mojang runtime，最后回退到系统 Java。用 `--java` 显式指定时会提示版本不符。

## 实例管理

```sh
hot-rs-launcher list-installed
hot-rs-launcher rename-version -v 1.21.4 --name my-pack
hot-rs-launcher copy-version -v my-pack --name my-pack-b
hot-rs-launcher remove-version -v my-pack-b --keep-saves
hot-rs-launcher backup -v my-pack --with-mods
hot-rs-launcher list-backups
hot-rs-launcher restore-backup ./backups/my-pack-20250101-120000.zip
```

- 重命名/复制会同步版本 JSON、客户端 JAR、加载器 profile 和 natives 目录，并在实例目录写入 `instance.json` 记录原始 Minecraft 版本；加载器 profile 查找和整合包导出依赖这条信息。
- `remove-version` 删除实例目录、加载器 profile 和 natives；`--keep-saves` / `--keep-mods` 可以保留存档或模组目录。CLI 不会交互确认，删除前请确认 `-v` 指向正确实例。
- 备份是 ZIP：包含 `saves/`、`config/`、`options.txt`、`servers.dat`、实例元数据和版本 JSON；`--with-mods` 额外包含 `mods/`。恢复默认写回备份中记录的实例，`-v` 可指定目标实例。

### 实例独立配置与游玩统计

```sh
hot-rs-launcher config -v 1.21.4                                 # 查看实例配置与游玩时长
hot-rs-launcher config -v 1.21.4 --ram 6G --gc zgc --fullscreen  # 写入实例级覆盖
hot-rs-launcher config -v 1.21.4 --server mc.example.com --notes "生存服"
hot-rs-launcher config -v 1.21.4 --json                          # JSON 输出
hot-rs-launcher config -v 1.21.4 --reset                         # 清除所有覆盖
```

- 每个实例的独立覆盖（内存、Java、GC、JVM 参数、窗口尺寸、全屏、直连服务器、备注）与游玩统计（启动次数、累计游玩时长、最后游玩时间）保存在 `versions/<id>/instance.json`。
- 运行 `play` 或从 TUI 启动时，显式传入的命令行参数优先级最高，其次继承实例覆盖，最后回退全局默认值；游戏正常或异常退出后自动累计游玩时长。

## 整合包（.mrpack 与传统 .zip）及拖放导入资产

```sh
# 导出与导入 Modrinth .mrpack 及传统 .zip 整合包（CurseForge / MCBBS / MultiMC / Prism / HMCL / 懒人包）
hot-rs-launcher export-modpack -v my-pack -o my-pack.mrpack
hot-rs-launcher import-modpack my-pack.mrpack --name my-pack --install-loader
hot-rs-launcher import-modpack ./BMC4-FORGE-1.20.1-v63-HF.zip --install-loader
hot-rs-launcher import-modpack ./pack.zip --cf-api-key "$CURSEFORGE_API_KEY" --manual-dir ~/Downloads

# 统一智能导入命令（在任意终端输入 `hot-rs-launcher import ` 后直接拖入文件回车即可）
hot-rs-launcher import ./pack.zip ./sodium.jar ./BSL.zip -v 1.20.1 --enable --install-loader
hot-rs-launcher import ./BMC4-FORGE-1.20.1-v63-HF.zip --dry-run --json
```

- **支持的整合包格式**：
  - **Modrinth**（`.mrpack` / `modrinth.index.json`）
  - **CurseForge**（传统 `.zip`，`manifest.json` + `overrides/` + 可选 `modlist.html`）：支持官方 CurseForge API（`--cf-api-key` / `MC_LAUNCHER_CF_API_KEY` / `CURSEFORGE_API_KEY`）、默认/国内镜像 MCIM 批量元数据与 CDN 加速（`mod.mcimirror.top`，`--official` 下不走镜像）以及 `api.curse.tools` / `api.cfwidget.com` 逐项回退；按 `classId` 与 `modlist.html` 自动分流至 `mods/`、`resourcepacks/`、`shaderpacks/` 与数据包目录（检测到 Paxi 时自动放入 `config/paxi/datapacks/`，OpenLoader 放入 `config/openloader/data/`，否则 `datapacks/`）；自动将 `recommendedRam`（按本机物理内存安全上限钳制）写入 `instance.json`。支持 `--manual-dir` 优先复用本地已下载的模组文件；遇到极少数作者禁止第三方下载的文件时，会在实例目录生成 `MISSING_FILES.txt` 列出精确下载链接而不丢弃已下载的数百个模组。
  - **MCBBS**（`mcbbs.packmeta`，支持 `addons`、`launchInfo`、`overrides/` 与可选 CurseForge `files`）
  - **MultiMC / Prism Launcher**（`mmc-pack.json` + `instance.cfg` + `.minecraft/`）
  - **HMCL**（`modpack.json` + `minecraft/` 或 `overrides/`）与**传统客户端懒人包 `.zip`**（自动识别内嵌 `versions/<id>/<id>.json` 与加载器，安全解压 `mods/`、`config/`、`resourcepacks/`、`shaderpacks/`、`saves/` 等）。
- **统一拖放导入资产（CLI `import` & TUI 全局拖放）**：
  - 自动解析文件管理器拖入终端的单/双引号、反斜杠转义、空格路径与 UTF-8 `file://` URI（支持一次拖入多个文件）。
  - 自动分类并安全导入：**整合包**（新建独立实例）、**模组 `.jar`**（校验 ZIP/SHA-1 后原子写入 `mods/`）、**世界存档**（`saves/`）、**资源包**（`resourcepacks/`）、**光影包**（`shaderpacks/`）、**数据包**（`config/paxi/datapacks/` 或 `datapacks/`）以及**实例备份**（自动恢复）。
  - `--dry-run` 仅检测并打印识别结果而不修改磁盘；`--install-loader` 在导入整合包后自动安装声明的加载器；`--enable` 自动启用导入的资源包/光影包。
- **导出 `.mrpack`**：导出时用 SHA-1 查询 Modrinth：能识别的模组写成 `downloads` 条目，其余（本地模组、禁用模组）放进 `overrides/mods/`，因此离线也能导出一个可用的包。

## 模组更新与崩溃诊断

```sh
hot-rs-launcher update-mods -v 1.21.4                # 只检查
hot-rs-launcher update-mods -v 1.21.4 --apply        # 下载并替换
hot-rs-launcher update-mods -v 1.21.4 --apply --all  # 包含已禁用模组
hot-rs-launcher diagnose -v 1.21.4
```

- 更新检查同样按 SHA-1 识别已安装 JAR，再查询当前 Minecraft 版本与加载器下最新的 Modrinth 版本；非 Modrinth 来源的 JAR 会显示为“无法识别”，不会被改动。已禁用的模组更新后保持禁用。
- 启动失败（退出码非 0）时会自动读取最新崩溃报告或 `logs/latest.log`，识别内存不足、Java 版本不符、模组依赖冲突、Mixin 失败、显卡/GLFW、登录会话、网络、磁盘/权限等常见问题并给出处理建议。`diagnose` 可随时手动执行。

## 存档与资源包

```sh
hot-rs-launcher list-saves -v 1.21.4
hot-rs-launcher list-saves -v 1.21.4 --json
hot-rs-launcher backup-save 'My World' -v 1.21.4
hot-rs-launcher import-save ./MyWorld.zip -v 1.21.4
hot-rs-launcher delete-save 'My World' -v 1.21.4 --yes

hot-rs-launcher list-resourcepacks -v 1.21.4
hot-rs-launcher enable-resourcepack MyPack.zip -v 1.21.4
hot-rs-launcher disable-resourcepack MyPack.zip -v 1.21.4
hot-rs-launcher import-resourcepack ./MyPack.zip -v 1.21.4
hot-rs-launcher delete-resourcepack MyPack.zip -v 1.21.4 --yes
```

- 存档列表读取 `level.dat` 的 gzip NBT（名称、版本、游戏模式、极限模式），并显示大小、修改时间和图标；`level.dat` 损坏时回退到文件夹名，不会阻止列表。
- `backup-save` 把单个世界压成 ZIP（含 `level.dat`、区域文件和图标），默认写入 `backups/saves/`；`import-save` 接受启动器备份或原版世界压缩包，自动处理顶层文件夹、`__MACOSX` 和重名（追加 `-2`），并校验解压后存在 `level.dat`。
- `delete-save` 需要 `--yes`；TUI 中对应操作为确认框。
- 资源包启用状态直接读写实例 `options.txt` 的 `resourcePacks` 列表（启用时置顶，并清理 `incompatibleResourcePacks`），不会重命名文件。`import-resourcepack` 接受 `.zip` 或文件夹并校验根目录 `pack.mcmeta`；删除时同步清理 options.txt 中的引用。
- `--json` 可用于脚本读取存档/资源包/光影列表，以及 `list-installed`、`list-mods`、`list-java`、`list-backups`、`config`、`speedtest`、`ping`、`doctor`、`prune`、`repair`。

## 资源搜索、详情页、智能推荐版本与下载

### 浏览与搜索（支持 5 类 Modrinth 资源）

```sh
hot-rs-launcher search --browse -v 1.21.4
hot-rs-launcher search sodium --limit 5 --page 2
hot-rs-launcher search sodium -v 1.21.4 --interactive      # 交互式选中结果直接进入详情页选版本安装
hot-rs-launcher search --browse --category optimization -v 1.21.4
hot-rs-launcher search-resourcepacks stay-true -v 1.21.4
hot-rs-launcher search-shaders complementary -v 1.21.4
hot-rs-launcher search-datapacks terralith -v 1.21.4
hot-rs-launcher search-modpacks fabulously-optimized
```

- 不提供关键词（或使用 `--browse`）时按下载量浏览热门项目；提供关键词时按相关度搜索。
- 加上 `-I` / `--interactive`（TTY 下）可在搜索结果后直接输入编号进入详情页，浏览版本并选择安装。
- `--page` / `--limit` 翻页，`--sort relevance|downloads|newest|updated` 排序，`--category` 过滤 Modrinth 分类（例如 `optimization`），`--json` 输出原始结果。
- 模组结果会标注已安装版本；光影结果会从 Modrinth 的加载器分类识别 `Iris`、`OptiFine` 或 `Iris + OptiFine`。

### 资源详情页与智能版本推荐（HMCL / PCL2 风格）

```sh
hot-rs-launcher detail sodium -v 1.21.4 --loader fabric              # 查看项目信息、智能推荐版本、适配 MC/加载器与依赖
hot-rs-launcher detail sodium -v 1.21.4 --all --channel release      # 显示全部版本并仅看正式版
hot-rs-launcher detail sodium -v 1.21.4 --filter 0.6 --json          # 筛选版本并输出结构化 JSON
hot-rs-launcher detail sodium -v 1.21.4 --install                    # TTY 下交互式挑选版本（回车即安装 ★ 智能推荐）
hot-rs-launcher detail stay-true -v 1.21.4 --install --yes           # 非交互直接安装 ★ 智能推荐版本
hot-rs-launcher detail bsl -v 1.21.4 --install --mod-version <VID>   # 直接安装指定版本 ID
```

- `detail`（别名 `project`、`info`、`search-more`）一次性拉取项目完整元数据、全量发布版本，并通过一次批量请求解析所有版本的依赖真实标题与已安装状态（同时结合 Modrinth SHA-1 与本地 JAR `fabric.mod.json` / `mods.toml` / `quilt.mod.json` 元数据识别已安装前置）。
- **智能推荐引擎（★）**：按当前实例的 Minecraft 版本（精确匹配 > 同次版本分支）、加载器（精确匹配 > Quilt 兼容 Fabric，光影额外感知 Iris / OptiFine 已装状态）、发布通道（正式版 > Beta > Alpha）、必需依赖满足度、不兼容冲突扣分以及发布时间综合打分；没有适配版本时绝不错误推荐不兼容构建。
- 在 TTY 下运行 `detail <slug> --install`（或 `search ... -I`）支持输入编号直接安装、`d <编号>` 查看该版本的完整 MC 版本/加载器/依赖/更新日志、`a` 切换仅看适配或全部版本、直接回车安装 `★` 智能推荐版本。

### 下载与安装

```sh
hot-rs-launcher download-resourcepack translations-for-sodium -v 1.21.4 --enable [--mod-version <VID>]
hot-rs-launcher download-shader bsl-shaders -v 1.21.4 --enable [--install-loader] [--mod-version <VID>]
hot-rs-launcher download-datapack terralith -v 1.21.4 [--mod-version <VID>]
hot-rs-launcher download-modpack fabulously-optimized [--name my-pack] [--install-loader] [--mod-version <VID>]
hot-rs-launcher install-mod iris -v 1.21.4 --loader fabric --yes [--mod-version <VID>]
```

- `download-resourcepack` 下载兼容当前版本或 `--mod-version` 指定的资源包到 `resourcepacks/`，`--enable` 立即写入 `options.txt`。
- `download-shader` 优先选择同时支持 Iris 和 OptiFine 的版本（或按 `--mod-version` 精确指定），下载到 `shaderpacks/` 并记录加载器支持；`--install-loader` 会在 Fabric/NeoForge 上安装 Iris、在 Forge 上安装 Oculus（及其必需依赖）。
- `download-datapack` 将数据包下载到当前实例的 `datapacks/` 目录；`download-modpack` 下载 `.mrpack` 整合包并自动导入为新独立实例。
- 只支持 OptiFine 的光影会提示手动从 optifine.net 安装；启动器不运行 OptiFine 安装器。
- `install-mod --yes` 自动安装必需依赖，`--no-deps` 跳过依赖处理；TUI 中的模组安装默认使用自动依赖。

### 光影管理

```sh
hot-rs-launcher list-shaders -v 1.21.4
hot-rs-launcher enable-shader BSL_v10.1.8.zip -v 1.21.4
hot-rs-launcher disable-shader -v 1.21.4
hot-rs-launcher import-shader ./Complementary.zip -v 1.21.4
hot-rs-launcher delete-shader BSL_v10.1.8.zip -v 1.21.4 --yes
```

- 启用状态写入 options.txt 的 `shaderPack`；检测到 OptiFine 时同时更新 `optionsof.txt`。
- 下载的光影会在实例的 `launcher_content.json` 记录来源与 Iris/OptiFine 支持，管理界面据此显示加载器标签；本地导入的光影显示为未知。

### 优化模组

```sh
hot-rs-launcher optimize-mods -v 1.21.4 --limit 8
hot-rs-launcher optimize-mods -v 1.21.4 --apply --yes
```

- 从 Modrinth 的 `optimization` 分类按下载量取推荐项，按当前版本与加载器过滤，并标注已安装；Iris/Oculus 属于光影加载器，不会出现在该列表。
- `--apply --yes` 批量安装缺失项，已安装的跳过，必需依赖自动安装；TUI 模组页按 `O` 触发同样的流程。

## 环境自检、网络工具与磁盘维护

```sh
hot-rs-launcher wizard                 # 交互式 CLI 引导向导（账号/源/内存/下载）
hot-rs-launcher speedtest [--json]     # 并发对比 Mojang Official 与 BMCLAPI 延迟与吞吐
hot-rs-launcher ping mc.example.com [--json] # 原生 TCP SLP 协议探测服务器状态与延迟
hot-rs-launcher servers [-v 1.21.4] [--ping] [--json] # 汇总书签/实例配置/servers.dat 并并发测服
hot-rs-launcher add-server host:port [--name 名称]    # 保存服务器书签到 launcher_servers.json
hot-rs-launcher remove-server host:port               # 删除服务器书签
hot-rs-launcher logs -v 1.21.4 [--lines 80] [--errors] [--crash] [--filter 关键词] [--follow] [--json]
hot-rs-launcher options -v 1.21.4 [--preset performance|balanced|quality] [key=value ...] [--filter 关键词] [--json]
hot-rs-launcher stats [--json]         # 别名 disk-usage：统计各目录与实例磁盘占用、模组数与游玩时长
hot-rs-launcher doctor                 # 平台、物理内存、目录权限、账号、实例、Java、下载源、网络、代理
hot-rs-launcher doctor --json          # 脚本可读；有 FAIL 时退出码为 1
hot-rs-launcher prune                  # 列出不被任何实例引用的库和资源（只预览）
hot-rs-launcher prune --yes            # 删除它们并报告回收空间
hot-rs-launcher repair                 # 只检查实例是否缺文件
hot-rs-launcher repair --yes --deep    # 重新校验 SHA-1 并补下缺失/损坏的文件
hot-rs-launcher completions bash|zsh|fish|powershell|elvish
```

- `wizard`（别名 `init`）在交互式终端中按步骤完成账号、下载源、物理内存推荐与版本下载配置；非 TTY 环境会直接报错退出。
- `speedtest` 并发探测官方与镜像源的延迟与下载速度并给出推荐；`ping` 使用原生 Minecraft Server List Ping TCP 握手返回服务器版本、协议号、在线人数、延迟与 MOTD。
- `doctor` 探测宿主机物理内存并给出智能 `-Xmx` 建议，报告当前下载源/分片/限速配置；从不访问钥匙串，也不会创建账号或密钥文件；网络检查失败只记为警告，离线实例仍可启动。设置 `MC_LAUNCHER_NO_NETWORK=1` 可完全跳过联网探测。
- `prune` 默认只预览，`--yes` 才删除。它先解析每个已安装实例的版本 JSON，只删除没有任何实例引用的 `libraries/**`（保留加载器 profile JSON）与 `assets/objects/**`；任一实例元数据无法解析时会拒绝执行，避免误删。
- `repair` 的默认检查只看文件是否存在，`--deep` 会重算 SHA-1。确认损坏后按 `--yes` 调用与 `download` 相同的幂等下载流程，不会改变实例存档或模组。
- `completions` 输出对应 shell 的补全脚本，包含全部动作与参数。

## 启动参数

```sh
hot-rs-launcher play -v 1.21.4 --gc g1
hot-rs-launcher play -v 1.21.4 --jvm-args "-Dfoo=bar -XX:+UseStringDeduplication"
hot-rs-launcher play -v 1.21.4 --server mc.example.com:25565
hot-rs-launcher play -v 1.21.4 --fullscreen --width 1920 --height 1080
hot-rs-launcher play -v 1.21.4 --dry-run
```

- `--gc`：`auto`（默认）、`g1`（Aikar 风格参数）、`zgc`（Java 21 自动启用分代）、`parallel`、`serial`、`none`。
- `--jvm-args` 按 shell 风格拆分（支持引号），作为独立 argv 传入，不经过 shell。
- `--server` 支持 `host`、`host:port` 和 `[IPv6]:port`；非法地址在参数解析阶段就会拒绝。
- `--dry-run` 不下载缺失文件、不刷新令牌、不启动游戏，只打印完整命令行，便于排查参数问题；`--no-diagnose` 关闭启动失败后的自动分析。

## 目录结构

```text
minecraft/
  .launcher_verify.json        # 可选：校验结果缓存（可安全删除）
  launcher_accounts.json       # 非敏感账号元数据
  launcher_servers.json        # 可选：CLI / TUI 共用的服务器书签列表
  launcher_tui.json            # 可选：TUI 偏好（语言、体验模式、主题、内存、限速、分片、源、Java 等）
  launcher_secrets.enc         # 可选：钥匙串不可用时的加密令牌（需用户同意）
  launcher_secrets.key         # 可选：上述加密文件的本地密钥（0600）
  versions/<id>/               # 该实例的 saves、mods、resourcepacks、shaderpacks、config、日志及客户端
    instance.json              # 可选：实例基准版本、加载器、独立参数覆盖与游玩统计
    launcher_content.json      # 可选：下载的光影包加载器支持与来源元数据
  libraries/                   # 共享库和加载器 profile
  assets/                      # 资源索引、对象及旧版虚拟资源
  natives/<id>/                # 原生库
  java/                        # 自动下载的 Java runtime
  backups/                     # backup 与 backup-save 生成的 ZIP（世界备份在 backups/saves）
  modpacks/                    # export-modpack 的默认输出目录
```

同一 Minecraft 版本下不同加载器仍共享游戏目录；切换加载器前请备份存档并检查 mods 兼容性。不要同时对同一个目录运行多个安装/账号写入操作。

## 开发与验证

```sh
cargo fmt --all -- --check
cargo test --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked --release
```

CI 在 Linux、Windows、macOS 执行上述命令。测试使用本地 HTTP/TCP fixture 和模拟钥匙串，不需要正版账号：覆盖分段 Range 并发下载、断流续传、全局限速、镜像健康熔断、统一批量调度器、SLP `ping`、实例 `config` 覆盖继承与 `wizard` 非 TTY 拒绝；Unix 上用假的 Java 可执行文件验证离线启动参数、工作目录和子进程退出码。TUI 使用 `TestBackend` 在多种终端尺寸下渲染全部 9 个界面（含「工具与维护」「关于」页）、全局命令面板、3 种体验模式与 5 套配色主题，并验证中英文切换、鼠标热区与下载遥测抽屉；本地发布前还使用 120×36 真实伪终端冒烟验证开场动画跳过、命令面板切主题、专家模式 `LIVE CLI EQUIVALENT`、中文渲染以及退出后终端恢复。非 TTY 下的 `tui` 与 `wizard` 会明确失败，不会阻塞 CI。这不是实际 Minecraft 图形界面或 Microsoft 服务的端到端测试。参见 [验证记录](docs/VALIDATION.md) 与 [TUI 说明](docs/TUI.md)。

## 许可证

沿用项目声明的 [`GPL-3.0-only`](LICENSE)，许可证全文取自 SPDX license-list-data 的 GPL-3.0-only 文本。本轮改动为原创修复，未复制其他启动器实现；依赖保留各自许可证。
