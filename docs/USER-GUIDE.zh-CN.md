# Hot-RS-Launcher 中文使用教程

[English guide](USER-GUIDE.en.md) · [首页](../README.md) · [按键速查](TUI.md) · [Microsoft](MICROSOFT.md) · [外置登录与内容源](SERVICES.md)

第一次使用，先在新目录完成 **构建 → 选身份 → 下载 → 检查 Java → 预演 → 启动**。仅需管理已有实例，可从第 4 节操作。全程使用一个 Rust 命令行程序，`tui` 也在终端里运行，不是独立 GUI；游戏本身需要图形环境。

## 1. 从源码安装

准备近期稳定版 Rust（含 Cargo）、系统链接器及 C/C++ 构建工具。Windows 使用匹配的 MSVC 构建工具，macOS 安装命令行开发工具。需要网络获取首次构建依赖，运行源码包不需要 Git。已解压源码时跳过前两条，直接在有 Cargo.toml 的目录构建。

```sh
git clone https://github.com/Hotsteel2901/mc_rs_cli_launcher.git
cd mc_rs_cli_launcher
cargo build --release --locked
./target/release/hot-rs-launcher --launcher-version
./target/release/hot-rs-launcher --help
```

在 Windows PowerShell 中用 `.\target\release\hot-rs-launcher.exe`。下文把可执行文件简称为 `hot-rs-launcher`；可以逐条替换为实际路径，或执行 `cargo install --path . --locked` 并把 Cargo 的 bin 目录加入 PATH。不要把 `-v` 当成程序版本，它选择 Minecraft 版本或实例。

**统一目录。** 默认游戏目录是可执行文件旁的 `minecraft`，不是当前工作目录。以下命令都从同一可写工作目录运行，显式传 `--dir ./minecraft`。换目录后要用同一绝对路径，带空格的路径加引号。不要直接指向重要存档或其他启动器的目录。

## 2. 第一次打开与按键

建议用 UTF-8 等宽字体和 96×28 以上窗口。中文低动效、英文标准界面任选其一；另有行式 `wizard`。

```sh
hot-rs-launcher tui --lang en --mode guided --theme emerald --no-splash --dir ./minecraft
hot-rs-launcher tui --lang zh --mode standard --theme nord --reduced-motion --dir ./minecraft
hot-rs-launcher wizard --dir ./minecraft
```

|目标|按键或操作|
|---|---|
|换页|1 概览、2 版本、3 模组、4 内容、5 账号、6 设置、7 活动、8 关于、9 工具。Tab / Shift+Tab 前后切换。|
|执行与返回|Enter 使用当前主操作，Esc 关弹窗、退出筛选或回首页。? / F1 打开帮助，↑↓、PgUp/PgDn、Home/End 浏览。Ctrl+P 或冒号调出命令面板。|
|找实例|2 → f 输入中文、名称或加载器，Enter 保留筛选并退出输入，Esc 清除。↑↓ 选行，v 设为当前，Enter 才是启动。|
|任务|j 展开/收起，c 请求取消进行中的任务，等待清理完成；F5 只重试失败的版本下载。l 查看活动，Esc 收起已结束任务。|
|退出|q 或 Ctrl+C。若仍在工作，先阅读确认内容；在输入框中先按 Esc。|

`guided` 有四步清单，加载器可跳过；`standard` 提供统计和近期活动；`expert` 显示等效命令和镜像信息，自动跳过开场。模式和主题均可从 6 调整。可选主题 `emerald`、`catppuccin`、`tokyo`、`nord`、`classic`。`--no-splash` 仅本次跳过开场，语言、动效等设置可通过 6 → s 保存到游戏目录的 `launcher_tui.json`。

52×16 是下限，更小请先放大。窄屏突出当前页和可点选的数字；高度足够时才上下排列表与详情。设置非空 `NO_COLOR` 可使用终端默认前景/背景；仅支持 256 色时自动转换；无可靠色彩能力时依靠文字、括号和强调。`TERM=dumb` 或非 TTY 不适合全屏界面，改用普通命令和 `--json`。

## 3. 选择身份

**离线档案**只用于本机或明确允许离线身份的环境，不提供微软权益。账号页按 a，或执行：

```sh
hot-rs-launcher offline Pixel --dir ./minecraft
hot-rs-launcher accounts --json --dir ./minecraft
```

**Microsoft Java 版。** 需要本人有权使用的账号和获准的应用。应用所有者在 [Entra 注册](https://learn.microsoft.com/en-us/entra/identity-platform/scenario-desktop-app-registration) 中开放个人 Microsoft 账号，开启“允许公共客户端流”，核对 [Minecraft API 审核](https://help.minecraft.net/hc/en-us/articles/16254801392141-New-Java-Edition-Game-Service-API-Review-or-Application-Process) 和 Xbox 要求。浏览器模式另登记移动/桌面应用回调 `https://login.microsoftonline.com/common/oauth2/nativeclient`。在 [Entra 管理中心](https://entra.microsoft.com/) 的“应用注册 → 概述”复制“应用程序（客户端）ID”。不要填写邮箱、对象 ID、租户 ID、密码或密钥，也不要借用别的启动器的应用。没有获批应用时，反复尝试设备码、卸载 Forge 或删除账号都不能解决此问题。

**在 TUI 修复缺少 ID 的提示。** 按 **5 → m** 会在缺配置时打开设置。也可直接按 **5 → i**。用 ↑↓ 或 End 查看完整说明，按 Enter，粘贴 UUID，再按 Enter 保存；Ctrl+U 清空输入，Esc 取消。替换已有 ID 会再次确认。保存不会自动登录；按 m 再选登录方式。5 → i → x 确认后只清除本目录 ID，不会退出账号。已登录会话需要刷新时，请恢复原先的 ID，或更换应用后重新登录。要本地游玩，按 a 并明确创建离线档案（会成为默认，不删除微软账号）。首次运行 `wizard` 时可选 2 浏览器、4 设备码、5 只设置 ID，默认 3 跳过。

**等效命令。** 将 `CLIENT_UUID` 换成获准值，所有操作使用和 TUI 相同的 `--dir`。TUI 原本没有指定目录时，命令也不加 `--dir`，使用可执行文件旁的 `minecraft`。第一条保存，第二条只显示来源，替换已保存的值需加 `--yes`。仅在需要清除时用 `microsoft-client --reset`。

```sh
hot-rs-launcher microsoft-client CLIENT_UUID --dir ./minecraft
hot-rs-launcher microsoft-client --json --dir ./minecraft
```

**优先级：** 运行时 `MC_LAUNCHER_CLIENT_ID` > 本目录的 `launcher_microsoft_client_id.txt` > 编译时 `HOT_RS_MICROSOFT_CLIENT_ID`。显式空值或非法覆盖会阻止回退。Fish 临时覆盖用 `set -gx MC_LAUNCHER_CLIENT_ID 'CLIENT_UUID'`。要写本地配置，先执行 `set -e MC_LAUNCHER_CLIENT_ID` 并重新打开启动器，避免写入被环境变量遮蔽的设置。用下面三条命令依次检查、登录、核对。

```sh
hot-rs-launcher login --device-code --check --json --dir ./minecraft
hot-rs-launcher login --device-code --dir ./minecraft
hot-rs-launcher accounts --json --dir ./minecraft
```

1. 首条仅做本机格式检查，`registration_verified=false` 属预期。格式正确不代表注册或授权通过。
2. 第二条或 5 → m → 设备码：只在自己发起的会话中打开本次返回的微软网址，核对应用名和账号，再在微软页面输入代码。凭据不交给聊天、启动器维护者或第三方。Esc / Ctrl+C 可取消，单次网络请求可能需等到超时。
3. 设备码出现不代表登录成功。还要通过 Xbox 用户票据、XSTS、Minecraft 令牌、Java 权益、Profile 和凭据保存。核对第三条公开信息，再实际启动，过期后验证刷新。浏览器模式去掉 `--device-code`，将完整回调网址只粘到同一进程的隐藏输入框；该流程校验 state 与 PKCE。
4. 令牌优先写系统钥匙串。明确同意的加密文件回退把密文和本地密钥放在同一目录，不能防止整个目录外泄。不要分享账号文件、截图、启动参数或原始日志。旧应用的令牌不能迁到新应用，需重新授权。

**外置登录。** 先完成第 4 节的版本下载。仅对信任、明确支持它的服务器使用。核实固定构建及 [authlib-injector 规范](https://github.com/yushijinhun/authlib-injector/blob/develop/wiki/src/en/launcher-technical-specification.md)。以下最后一条是需要退出并撤销时才执行的操作。

```sh
hot-rs-launcher install-injector --dir ./minecraft
hot-rs-launcher login-yggdrasil -v 1.21.4 --dir ./minecraft
hot-rs-launcher accounts --json --dir ./minecraft
hot-rs-launcher logout-yggdrasil -v 1.21.4 --revoke --dir ./minecraft
```

账号页 y 绑定、Y 解绑。输入可信 HTTPS API 根地址或 `ely.by`；检查完整服务端地址，确认后输入该服务专用密码并选角色，绝不用微软密码。Ely.by 登录与游戏代理地址不同，若启用二步认证遵循[其协议](https://docs.ely.by/en/minecraft-auth.html)，在隐藏框输入 `password:code`。只绑定指定实例，不设为全局默认，不产生微软正版权益。启动前检查固定 1.2.8 构建 56 的 SHA-256，详见 [服务说明](SERVICES.md)。仅本机解绑省略 `--revoke`。换服务器、改名或删除前先解绑；复制实例不复制绑定。

## 4. 下载、Java 与首次启动

`1.21.4` 是示例，不表示最新。默认自动选择来源；手选用 `--official` 或 `--bmcl` 二选一。弱网可加 `--max-speed 5M`，仅在诊断不兼容的代理或 Range 服务时试 `--no-chunked`。

```sh
hot-rs-launcher list-versions --dir ./minecraft
hot-rs-launcher download -v 1.21.4 --threads 8 --dir ./minecraft
hot-rs-launcher list-installed --json --dir ./minecraft
hot-rs-launcher list-java --dir ./minecraft
hot-rs-launcher play -v 1.21.4 --ram 4G --dry-run --dir ./minecraft
hot-rs-launcher play -v 1.21.4 --ram 4G --dir ./minecraft
```

在 1 按 n，选正式版或快照，核对版本再确认。版本列表出现目标后，检查首页的“需要 / 检测”：前者来自版本元数据，后者是当前探测结果，可能被每实例配置或托管运行时覆盖。缺少所需 Java 时，在 9 的工具列表安装可用运行时，或用 `hot-rs-launcher install-java --java-major 21 --dir ./minecraft`；在 6 选择实际可执行文件，也可用 `--java`。不要只凭 Java 版本号推断加载器兼容。`--dry-run` 不启动游戏或验证真实授权。留足系统内存，4G 只是示例。

## 5. 独立实例与加载器

先复制一个测试实例，避免影响原存档。下面以 Fabric 为例。原版可跳过加载器安装；Quilt、Forge、NeoForge 分别使用 `install-quilt`、`install-forge`、`install-neoforge` 和对应启动开关。操作前关闭游戏，只安装支持该版本的加载器和可信模组。

```sh
hot-rs-launcher copy-version -v 1.21.4 --name workshop --dir ./minecraft
hot-rs-launcher config -v workshop --ram 4G --notes "Test instance" --dir ./minecraft
hot-rs-launcher config -v workshop --json --dir ./minecraft
hot-rs-launcher install-fabric -v 1.21.4 --dir ./minecraft
hot-rs-launcher play -v 1.21.4 --fabric --dry-run --dir ./minecraft
```

本例仅在 `workshop` 演示独立配置，随后在明确指定的 `1.21.4` 安装 Fabric。配置落在 `versions/实例名/instance.json`；`config -v workshop --reset` 清除覆盖值。TUI 2 → v 选当前，K 编辑，i 安装加载器，R 改名，B 备份。命令行显式选择目标，不要把列表高亮当作已选用。

## 6. 查找与安装内容

### Modrinth

先搜索，随后查看具体版本和依赖，再决定安装。下面的项目名仅作示例，若详情没有适配文件请停止。模组页 s 进入浏览，Tab 转到结果，Enter 查看详情，↑↓ 选版本，R 使用推荐项，m/l/c/s/a 切换筛选与排序，d/g 查看依赖，Esc 返回。

```sh
hot-rs-launcher search sodium -v 1.21.4 --loader fabric --dir ./minecraft
hot-rs-launcher detail sodium -v 1.21.4 --loader fabric --dir ./minecraft
hot-rs-launcher install-mod sodium -v 1.21.4 --loader fabric --dir ./minecraft
hot-rs-launcher list-mods -v 1.21.4 --json --dir ./minecraft
hot-rs-launcher update-mods -v 1.21.4 --dir ./minecraft
```

`--mod-version` 指定 Modrinth 版本 ID；`install-mod --yes` 可能自动安装必需依赖。更新先预览，备份后再考虑 `--apply`。`search-resourcepacks`、`search-shaders`、`search-datapacks`、`search-modpacks` 用于其他分类；光影需要兼容的渲染模组。

### CurseForge

使用自己的[官方 API 授权](https://docs.curseforge.com/rest-api/)，从密码管理器在运行时注入 `MC_LAUNCHER_CF_API_KEY` 或 `CURSEFORGE_API_KEY`，不把密钥放进命令行、截图、仓库或可分发二进制。把下面 PROJECT_ID 和 FILE_ID 换成查询返回的不同数字。最后一条会实际安装，确认前先看依赖与分发许可。

```sh
hot-rs-launcher cf-search sodium -v 1.21.4 --loader fabric --page 1 --limit 10 --json --dir ./minecraft
hot-rs-launcher cf-search --browse --cf-kind resourcepacks -v 1.21.4 --dir ./minecraft
hot-rs-launcher cf-detail PROJECT_ID -v 1.21.4 --loader fabric --json --dir ./minecraft
hot-rs-launcher cf-detail PROJECT_ID -v 1.21.4 --loader fabric --install --mod-version FILE_ID --yes --dir ./minecraft
```

在首页、模组页或内容页按大写 C，进入行式选择器。选分类、输入关键词或 * 浏览、按提示筛选，n/p 翻页；选项目后再选具体文件，确认才安装，取消后回到原终端界面。分类为 `mods`、`resourcepacks`、`shaders`、`modpacks`；整合包用新实例名 `--name`。必需项目只列出，不会自动代装。作者禁分发、无 URL 或校验信息不足时只从作者许可的项目页手动获取，绝不猜 CDN。文件已存在、摘要不对、压缩包损坏或文件系统不支持所需硬链接时会停止。

## 7. 导入、存档与备份

先关游戏。把示例路径换成自己的文件，用引号包住空格。TUI 可拖入文件，看到导入预览后再确认；不支持拖入的终端可直接输入路径。`--dry-run` 只做识别，不保证所有上游文件均可获取。

```sh
hot-rs-launcher import "./Downloads/Pack One.mrpack" --dry-run --dir ./minecraft
hot-rs-launcher import-modpack "./Downloads/Pack One.mrpack" --name pack-one --dir ./minecraft
hot-rs-launcher list-saves -v 1.21.4 --json --dir ./minecraft
hot-rs-launcher backup-save "My World" -v 1.21.4 --dir ./minecraft
hot-rs-launcher backup -v 1.21.4 --with-mods --dir ./minecraft
hot-rs-launcher list-backups --json --dir ./minecraft
```

传统 ZIP 整合包也可先用 `import` 预览。需要手动补件时检查 `MISSING_FILES.txt`，将获准文件放入 `--manual-dir` 指定的目录。启动前核对加载器和缺失项。内容页 4 → t 切换存档、资源包、光影；i 导入，存档上 Enter 备份，资源包或光影上 Space 启停。

备份在 `backups/`。实例备份含存档、配置、options.txt、servers.dat、实例和版本元数据；模组要加 `--with-mods`。它不是全目录镜像，不含完整客户端、全部依赖、账号或全部资源包。复制备份到另一块盘，另存重要自定义文件。先在新目录用相同 ID 试恢复，再补齐游戏与加载器文件，检查存档；恢复到已有目录可能覆盖同名文件。将 NAME.zip 换成实际备份名。

```sh
hot-rs-launcher restore-backup "./minecraft/backups/NAME.zip" --dir ./restore-check
hot-rs-launcher remove-version -v workshop --keep-saves --dry-run --json --dir ./minecraft
```

第二条**只预览**。仅在核对目标、备份和保留项后，才把 `--dry-run --json` 换成 `--yes` 实际删除。别名 `delete-version` 同样要求确认；可加 `--keep-mods`。不要为了删除而绕过目录保护。绑定外置账号的实例应先解绑。

## 8. 排错、维护与脚本

以下先看结果，不带 `--yes`。`doctor` 可能检查网络；`repair --deep` 会读取大量文件。仅在确认有备份并理解更改时才使用修复或清理的确认选项。

```sh
hot-rs-launcher doctor --json --dir ./minecraft
hot-rs-launcher logs -v 1.21.4 --errors --lines 80 --dir ./minecraft
hot-rs-launcher diagnose -v 1.21.4 --dir ./minecraft
hot-rs-launcher repair --deep --dir ./minecraft
hot-rs-launcher prune --dir ./minecraft
```

|症状|先查什么|
|---|---|
|找不到实例或账号|比较每条命令的绝对 `--dir`、`list-installed --json` 和 `accounts --json`；检查筛选是否尚未清空。|
|窗口太小、按键不生效|放大至 52×16 以上；先退出输入框、选择器或帮助。确认 stdin/stdout 都连着终端，切换支持中文的字体。|
|微软登录失败|config 检查客户端 UUID，AADSTS7000218 检查公共客户端，50011 检查回调。xsts 检查 Xbox 资料和家庭许可，ownership/profile 检查 Java 版权益和角色。不要发原始凭据。|
|外置身份无法启动|核对当前实例、提供方及固定 JAR 摘要。禁止混用其他 Java agent；不要靠替换 UUID 或跳过校验“修复”。|
|403 / 429 / SHA 错误|403 先确认许可与来源；429 等服务端要求的时间；摘要不符停止安装。用 l 查活动，不要循环狂按 F5。|
|加载器或模组崩溃|先恢复最后可用备份，比较 Java、游戏和加载器版本。逐个停用新增模组后再试，日志分享前去除用户名、路径、地址和令牌。|

脚本固定路径和版本，先看退出码，再解析支持 `--json` 的 stdout；不要把普通日志当 JSON。`tui`、`wizard` 与交互登录不应由无终端作业驱动。当前验证覆盖 Linux 本机 CLI、PTY、合成 HTTP 与模拟 Java，不代表真人微软、Ely.by、官方 CurseForge 密钥、实际游戏或所有平台已通过。见[复现步骤](REPRODUCE.md)。
