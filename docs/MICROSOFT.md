# Microsoft Java 版登录：配置、使用和排错

[中文教程](USER-GUIDE.zh-CN.md) · [English guide](USER-GUIDE.en.md) · [TUI 快捷键](TUI.md)

设备码登录没有通用的内置应用 ID。应用所有者负责注册、公开客户端设置和 Microsoft/Minecraft 的许可；玩家不需要也不应向启动器、开发者或聊天工具提交微软密码、令牌、回调链接、设备码、密钥或账号文件。

## 1. 先检查客户端

- 应用所有者在 [Microsoft Entra 管理中心](https://entra.microsoft.com/) → 应用注册 → [新注册](https://learn.microsoft.com/graph/auth-register-app-v2)，选择支持 **个人 Microsoft 账号** 的受众（Personal Microsoft accounts，或包含个人账号的多租户受众）。使用 **应用程序（客户端）ID**，不是对象 ID、租户 ID 或密钥。
- 在“身份验证”中打开 **允许公共客户端流 / Allow public client flows**，保存设置。浏览器流程还要在“移动和桌面应用程序 / Mobile and desktop applications”中登记精确回调 <https://login.microsoftonline.com/common/oauth2/nativeclient>；设备流本身不需要回调。
- 这是公开桌面应用，不创建、收集或打包 client secret。应用所有者应根据 [Minecraft Java Edition Game Service API 申请与审核](https://help.minecraft.net/hc/en-us/articles/16254801392141-New-Java-Edition-Game-Service-API-Review-or-Application-Process) 及 Xbox 要求确认应用获准。**UUID 格式合法不代表注册、授权、审核或持有游戏已通过**。无法替其他应用借用 ID 或通过本地设置绕过审核。
- 仅使用应用所有者批准供本启动器使用的客户端 ID。玩家没有获准的应用 ID 时，不必反复点登录或删除账号；请联系启动器维护者。登录配置与 Java、Forge、下载源无关。

### 在终端里设置，不必每次导出环境变量

1. 进入 **5 账号 → m**。配置缺失或格式不正确时先显示本地设置，不会打开浏览器、申请设备码或修改账号。直接按 **5 → i** 也可查看当前来源。小窗口用 ↑↓、PgUp/PgDn、Home/End 或滚轮阅读。
2. 按 **Enter**，粘贴“应用程序（客户端）ID”的 36 位 UUID，再按 **Enter** 保存。输入已遮蔽，Ctrl+U 清空。已有本地 ID 时会再次确认。按 **Esc** 取消当前操作；如需切换成离线档案，明确按 **a** 并输入名称，它会成为默认账号但不删除微软账号，不可替代正版登录。
3. 保存以后仍不会联网。按 **m**，选择“设备码”或“浏览器”再回车。**目前已有账号的会话需要刷新**时，如果找不到 ID，也会回到设置。恢复原 ID 后可以重试启动。切换应用后请重新登录，不能跨应用使用刷新令牌。
4. **5 → i → x** 确认后只移除本地 ID。不会退出账号，也不会修改环境变量或编译值。

等效 CLI（将 `CLIENT_UUID` 替换为获准值）。每条命令必须指向**同一个游戏目录**。原来不带 `--dir` 启动 TUI 时，下列命令也省略它，默认位置在可执行文件旁边的 `minecraft`，不是当前工作目录。

```sh
hot-rs-launcher microsoft-client CLIENT_UUID --dir ./minecraft
hot-rs-launcher microsoft-client --json --dir ./minecraft
hot-rs-launcher login --device-code --check --json --dir ./minecraft
```

`microsoft-client` 不带值只显示来源与帮助。替换旧值需显式添加 `--yes`。仅在确实要清除时执行 `hot-rs-launcher microsoft-client --reset --dir ./minecraft`。配置是游戏目录的 `launcher_microsoft_client_id.txt`，只写公开 ID，不接受密钥。建议在信任的游戏目录里运行，授权时仍要核对应用发布者。`wizard --lang zh` 的新用户账号步骤提供 2 浏览器、4 设备码、5 只配置 ID，回车默认跳过。新填 ID 后还会单独询问是否开始授权。

### 配置优先级

`MC_LAUNCHER_CLIENT_ID`（运行时）> 当前游戏目录的保存值 > `HOT_RS_MICROSOFT_CLIENT_ID`（编译时）。`client_id_source` 可能是 `environment`、`saved`、`build` 或 `missing`。`saved_client` 只表示本地配置文件存在，不保证其有效。显式空值、无效值或不可读文件阻止回退；设置了运行时变量时不能再保存另一个被遮蔽的值。清除本地值后，仍可能有环境变量或编译值生效。

Fish（以下是**临时覆盖**的替代方案）：

```fish
set -gx MC_LAUNCHER_CLIENT_ID 'CLIENT_UUID'
hot-rs-launcher login --device-code --check --json --dir ./minecraft
```

要改用本地保存值，先用 `set -e MC_LAUNCHER_CLIENT_ID` 清除覆盖，再从该终端重新启动。如果启动脚本每次设置变量，请同步修改该脚本。

Bash / zsh：

    export MC_LAUNCHER_CLIENT_ID='替换为已获准的应用程序客户端 UUID'
    hot-rs-launcher login --device-code --check --json
    hot-rs-launcher login --check --json

PowerShell：

    $env:MC_LAUNCHER_CLIENT_ID = '替换为已获准的应用程序客户端 UUID'
    hot-rs-launcher.exe login --device-code --check --json

检查不联网，不输出 ID。client_id_format_valid=true 仅说明格式正确；registration_verified=false 是预期值，不是在线检查失败。开发者可在构建环境配置 HOT_RS_MICROSOFT_CLIENT_ID 后执行 cargo build --release --locked，不把账号令牌或密钥写入源码。

## 2. 交互登录

- 设备流：在交互终端中执行 **hot-rs-launcher login --device-code --dir ./minecraft**，或 TUI → 5 → m → 设备码。只在自己主动发起的流程中，打开微软本次返回并经白名单检查的地址，核对应用名和账号再输入代码。Esc 或 Ctrl+C 取消；已发出的单次轮询会受网络超时限制。输入操作不要录屏。
- 浏览器：**hot-rs-launcher login --dir ./minecraft**。使用随机 state 和 S256 PKCE。浏览器未自动打开时可自己打开终端展示的登录地址。完成后只将完整回调地址粘贴到同一进程的隐藏输入框；仅粘贴 code 不够。地址、状态不匹配及拒绝授权会终止流程。
- 完成标准：不是拿到设备码，而是 Microsoft → Xbox 用户票据 → XSTS → Minecraft 访问令牌 → Java 权益 → Java Profile → 安全写入均成功。用 **hot-rs-launcher accounts --dir ./minecraft --json** 查公开元数据；用自己有权使用的实例实际登录并在过期后复测刷新。没有账号时可使用独立的 offline 模式，只用于允许离线身份的环境。
- 凭据优先写系统钥匙串。无钥匙串的环境才考虑经明确同意的加密文件回退；密钥和密文同目录，因此它不能抵御能读取整个游戏目录的人。禁止上传 launcher_secrets.*、账号 JSON、敏感截图或原始日志。启动 Java 时 Minecraft 令牌按游戏协议传入子进程，同用户权限的进程或不可信模组仍可能读取，务必只运行可信 Java、加载器和模组。

## 3. 只报告阶段与状态码

| 位置 | 先查什么 |
|---|---|
| config | 客户端 UUID、是否运行在交互终端；不要把客户端密钥当 ID |
| device / poll / browser / refresh | AADSTS700016：受众或 ID；7000218：公共客户端；50011：回调；70011：应用权限与 scope。过期、撤销、拒绝授权请重新发起；HTTP 429 遵守 Retry-After |
| xbox / xsts | 检查个人账号 Xbox 档案、年龄、地区及家庭账户许可；不要更换身份或绕过限制 |
| minecraft | 检查应用访问 Minecraft Services 的批准状态及 Xbox 服务可用性 |
| ownership | API 未返回识别的 game_minecraft / product_minecraft 时停止；确认账号持有 Java 版或有效的相应订阅。未知权益名不视作成功 |
| profile | 404 时检查 Minecraft 官网的 Java 版档案，包括玩家名称是否已创建 |
| 存储 | 解锁系统钥匙串并确认目录权限；不要把令牌放进配置文件。失败时保留上一次可用元数据，旧令牌是否仍有效由发行方决定 |

### 开发者依据与回归

基线将历史 Live 客户端、Live 浏览器/刷新端点与消费者 v2 设备端点混用，显示固定验证地址；本版各入口使用 consumers/oauth2/v2.0、XboxLive.signin 与 XboxLive.offline_access。轮询等待服务给定 interval（缺省 5 秒），遇 slow_down 每次再加 5 秒，超时退避，超过有效期停止。浏览器和设备码两条路径共用权益及档案检查。上游服务的具体拒绝原因仍须由应用所有者在获准环境验证；不依据本地测试推断某个线上账号的状态。

技术依据：[Microsoft 设备流](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-device-code) · [桌面注册](https://learn.microsoft.com/en-us/entra/identity-platform/scenario-desktop-app-registration) · [授权码与 PKCE](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-auth-code-flow) · [Xbox 网站身份验证](https://learn.microsoft.com/en-us/gaming/gdk/docs/services/fundamentals/s2s-auth-calls/service-authentication/live-website-authentication) · [RFC 8628 第 3.5 节](https://www.rfc-editor.org/rfc/rfc8628.html#section-3.5)。Minecraft 私有接口缺少完整稳定规范，另交叉核对 [Prism Launcher 的设备请求和权益解析源码](https://github.com/PrismLauncher/PrismLauncher/tree/develop/launcher/minecraft/auth/steps)，不以其他启动器的注册信息替代本项目注册。

本机回归：cargo test --locked auth::。只使用合成凭据、虚拟时钟和本机 HTTP；生产构建不提供替换 Microsoft 授权服务器的选项。
