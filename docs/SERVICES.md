# 内容服务与外置登录

[中文教程](USER-GUIDE.zh-CN.md) · [English guide](USER-GUIDE.en.md) · [TUI 快捷键](TUI.md)

## 外置账号不是 Microsoft 账号

只在信任且明确支持该提供方的服务器/实例使用。实例必须先安装，版本号示例应替换为自己的实例 ID；同一游戏目录的操作始终带同一 --dir。只输入外置服务专用密码。不要输入微软密码，不要把任何凭据写在命令行、配置、工单或聊天里。

    hot-rs-launcher install-injector --dir ./minecraft
    hot-rs-launcher login-yggdrasil -v 1.21.4 --dir ./minecraft
    hot-rs-launcher accounts --json --dir ./minecraft
    hot-rs-launcher play -v 1.21.4 --dry-run --dir ./minecraft
    hot-rs-launcher play -v 1.21.4 --dir ./minecraft
    hot-rs-launcher logout-yggdrasil -v 1.21.4 --dir ./minecraft --revoke

- TUI 的 5 号账号页按 y 开始，Y 解绑当前活跃实例。用绑定前展示的完整 API 地址核验服务，明确输入 y 后才会请求凭据，返回多个角色时输入角色序号。Esc / Ctrl+C / 留空取消。外置账号不能设为全局默认；换服务或角色前先解绑。按 Y 后输入 y 只删本机，输入 revoke 先请求服务端使令牌失效。CLI 去掉 --revoke 同样只解绑本机。远端撤销失败不声称成功。
- 可直接输入可信的 HTTPS API 根地址，或 login-yggdrasil 后跟该地址。拒绝 URL 中的用户名、密码、查询及片段；发现头 X-Authlib-Injector-API-Location 仅自动跟随同源地址。若有意跨域，核对后明确输入新地址。Provider 变更、令牌与角色 UUID 不一致、缺少凭据、元数据不合法、文件 SHA 不符均停止，不降级成离线/微软身份。
- Ely.by 用户输入 **ely.by**。认证服务器是 https://authserver.ely.by，游戏代理根为 https://account.ely.by/api/authlib-injector，不能把两者互换。启用二步验证的用户在隐藏密码框内使用官方 password:code 格式。只测试过协议字段与本地模拟，不表示线上服务或特定账号已授权。
- 启动时对绑定的 instance、provider、UUID 取独立凭据，先验证，失效时尝试刷新；服务拒绝时重新登录。绑定不跟随复制，已绑定实例的改名/删除前需解绑。不把外置身份、令牌或权益提交给 Minecraft Services，外置认证也不能提供任何微软正版权益。
- 本机文件 .hot-rs/authlib-injector-1.2.8.jar，固定 [官方构建 56](https://authlib-injector.yushi.moe/artifact/56/authlib-injector-1.2.8.jar)，SHA-256 **9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10**。联网获取和每次真实外置启动前校验；不跟随重定向，不下载浮动最新版，不覆盖摘要异常的文件。手动放置后可用 install-injector 重新校验摘要。dry-run 不下载、不刷新、不做在线验证。正式运行只在已绑定实例上注入固定代理和预取的服务元数据，不兼容同时注入其他 Java agent 的实例。源码包不含该第三方 JAR。

依据：[authlib-injector 启动器规范](https://github.com/yushijinhun/authlib-injector/blob/develop/wiki/src/en/launcher-technical-specification.md)、[服务端规范](https://github.com/yushijinhun/authlib-injector/blob/develop/wiki/src/en/yggdrasil-server-technical-specification.md)、[Ely.by Minecraft 授权](https://docs.ely.by/en/minecraft-auth.html)、[Ely.by 与 authlib-injector](https://docs.ely.by/en/authlib-injector.html)。

## CurseForge Core API

从 [CurseForge 官方开发者入口及 REST 说明](https://docs.curseforge.com/rest-api/) 取得自己有权使用的 API 密钥，建议用系统凭据管理器在运行时注入 MC_LAUNCHER_CF_API_KEY 或 CURSEFORGE_API_KEY。维护者可以在构建/部署环境中配置启动包装器读取此变量，无需把密钥编译进可分发二进制。兼容已有 --cf-api-key，但不推荐，命令行可能被进程列表或历史记录保存。新检索只访问 https://api.curseforge.com，不向镜像或下载地址发送 API key；不改变 Modrinth 原有命令。

    hot-rs-launcher cf-search sodium -v 1.21.4 --loader fabric --sort downloads --page 1 --limit 10 --json
    hot-rs-launcher cf-search --browse --cf-kind resourcepacks -v 1.21.4 --json
    hot-rs-launcher cf-search --browse --cf-kind shaders --json
    hot-rs-launcher cf-search --browse --cf-kind modpacks --json
    hot-rs-launcher cf-detail PROJECT_ID -v 1.21.4 --loader fabric --json
    hot-rs-launcher cf-detail PROJECT_ID -v 1.21.4 --install --mod-version FILE_ID --yes --json
    hot-rs-launcher cf-detail PACK_ID --install --mod-version FILE_ID --name MyPack --manual-dir ~/Downloads --yes

PROJECT_ID、PACK_ID 和 FILE_ID 均换成搜索或详情返回的数字。支持 --category 数字、--sort downloads/updated/newest，默认采用服务端精选排序。每页最多 50 项，最多取前 10000 条。TUI 首页、模组页和内容页按大写 C 进入终端选择器，或 Ctrl+P 搜索 CurseForge。按提示选类别、关键词（* 表示浏览）、加载器、项目 ID 和文件 ID，n/p 翻页，y 确认，留空/Esc 退出。搜索/安装时会临时回到行式终端，结束后恢复原 TUI；无需图形浏览器。尚无实例时可先下载版本或导入整合包。

安装前核对发布渠道、版本、加载器、分发授权与 required_projects。**依赖项目不会自动代装**，请分别查阅对应项目的可用版本。模组、资源包和光影分别放入目标实例的 mods、resourcepacks 和 shaderpacks，资源包和光影的启用操作仍由原有内容管理命令处理。整合包导入到新实例，使用既有 manifest 导入器；需自行检查是否安装对应 loader。禁止分发、URL 缺失、不可信下载域、文件不可用或缺少 SHA-1/大小时，只给出项目文件页，不能推测 CDN。人工获取仅限作者允许的渠道。整合包若仅部分文件可取，检查 missing_files 和 MISSING_FILES.txt 后再启动，全部不可取时不发布空壳。

下载先进入同一 versions 目录下的临时空间，校验大小、SHA-1、ZIP 条目路径、解压预算、CRC 和类型标志，最后才原子发布。目标已存在或不支持硬链接会报错，旧文件不会被覆盖。SHA-1 是上游提供的完整性字段，不是作者签名或安全审计；请只安装信任的代码。授权阻断、HTTP 403/429 等错误不得通过猜链、伪造或转交他人密钥解决。
