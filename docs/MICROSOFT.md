# Microsoft Java 版登录：配置、使用和排错

[中文教程](USER-GUIDE.zh-CN.md) · [English guide](USER-GUIDE.en.md) · [TUI 快捷键](TUI.md)

设备码登录没有通用的内置应用 ID。应用所有者负责注册、公开客户端设置和 Microsoft/Minecraft 的许可；玩家不需要也不应向启动器、开发者或聊天工具提交微软密码、令牌、回调链接、设备码、密钥或账号文件。

## 1. 先检查客户端

- 应用所有者在 Microsoft Entra 管理中心 → 应用注册 → 新注册，选择支持 **个人 Microsoft 账号** 的受众（Personal Microsoft accounts，或包含个人账号的多租户受众）。使用 **应用程序（客户端）ID**，不是对象 ID、租户 ID 或密钥。
- 在“身份验证”中打开 **允许公共客户端流 / Allow public client flows**，保存设置。浏览器流程还要在“移动和桌面应用程序 / Mobile and desktop applications”中登记精确回调 <https://login.microsoftonline.com/common/oauth2/nativeclient>；设备流本身不需要回调。
- 这是公开桌面应用，不创建、收集或打包 client secret。应用所有者应根据 [Minecraft Java Edition Game Service API 申请与审核](https://help.minecraft.net/hc/en-us/articles/16254801392141-New-Java-Edition-Game-Service-API-Review-or-Application-Process) 及 Xbox 要求确认应用获准。**UUID 格式合法不代表注册、授权、审核或持有游戏已通过**。无法替其他应用借用 ID 或通过本地设置绕过审核。
- 玩家使用启动器维护者获准并公开的客户端 ID，或自己合法注册并获准的应用 ID。运行期变量 MC_LAUNCHER_CLIENT_ID 优先于编译时 HOT_RS_MICROSOFT_CLIENT_ID；显式空值会阻止意外回落。两者都未配置时只会在本地提示。已保存账号不因配置缺失被清空；旧客户端颁发的刷新令牌不能跨应用迁移，切换应用后需要重新登录。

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
