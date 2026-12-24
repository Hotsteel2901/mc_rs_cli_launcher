# 本机验收与复现

本工作树基于 [a9b130b01f283dea6259fab4686cf79f6ffe8fa1](https://github.com/Hotsteel2901/mc_rs_cli_launcher/tree/a9b130b01f283dea6259fab4686cf79f6ffe8fa1)，保留 2.9.0 版本号。使用含 rustfmt/clippy 的稳定版 Rust。开发工具箱使用 Python 3.11+；Linux 的 PTY 验收还需要 pyte、Pillow、Noto Sans CJK 和 DejaVu Sans Mono，均非启动器运行时依赖。

## 构建与测试

    cargo fmt --all -- --check
    cargo clippy --locked --all-targets -- -D warnings
    cargo test --locked --all-targets
    cargo test --locked preview_dashboard_for_manual_review -- --ignored
    cargo build --locked --release
    python3 tools/package.py --out dist

已有缓存可加 --offline。最后一条在本地创建当前宿主的 ZIP 与 SHA-256 文件，解出程序在本地核对版本及字节摘要；不会发布。输出目录中已存在同名 ZIP 时拒绝覆盖。可以用 cargo install --path . --locked --root 自己指定的目录 从本地源码安装。手动 [Verify native packages](../.github/workflows/verify-packages.yml) 工作流仅在手动触发时运行，为 Linux x64/arm64、Windows x64、macOS Intel/Apple Silicon 的原生 Runner 做测试、构建和校验。配置只读仓库内容，不推送发布、不签名、不访问账号、未在此运行远端 Actions。SHA-256 是完整性校验而非作者签名；外部分发时必须遵守 GPL 并同时提供对应完整源码。签名、包管理器上架及公开发布要另经维护者授权。

## 终端与协议

请只使用临时测试目录；不要在命令里写真实账号。脚本生成的身份、令牌、文件、服务器和 Java 进程都是模拟的。用 [外置登录说明](SERVICES.md) 取得并校验固定 JAR，测试只校验它的字节并检查传往模拟 Java 的参数，不执行 JAR。本项目的 Microsoft 测试走仅在单元测试构建中存在的回环 HTTP 路由，不接受生产域名重写。外置和内容的端到端 fixture 由脚本固定到显式的本机 IPv4 端口，替换为合成的密钥值；不要在真实会话中设置 HOT_RS_FIXTURE_ORIGIN 或 MC_LAUNCHER_CF_API_BASE。

    python3 tools/replay_services.py target/release/hot-rs-launcher --injector /path/to/authlib-injector-1.2.8.jar --shots /tmp/hot-screens
    python3 tools/replay_download_tui.py target/release/hot-rs-launcher --shots /tmp/hot-screens
    python3 tools/bench_tui.py target/release/hot-rs-launcher --shots /tmp/hot-screens
    python3 tools/replay_accessibility.py target/release/hot-rs-launcher --shots /tmp/hot-contrast
    python3 tools/replay_microsoft_setup.py target/release/hot-rs-launcher --shots /tmp/hot-ms-setup
    python3 tools/check_guides.py target/release/hot-rs-launcher

双语操作见[中文教程](USER-GUIDE.zh-CN.md)和 [English guide](USER-GUIDE.en.md)。辅助功能脚本覆盖 52×16、76×22、80×24、116×34、五主题、真彩色 / 256 色 / NO_COLOR / 低色深、首页 → 账号空态 → Tab → 中文筛选 → Shift+Tab → 帮助 → 恢复终端。

Microsoft 设置脚本使用未嵌入应用 ID 的标准构建，临时游戏目录和合成 UUID。测试游戏目录隔离、错误值、覆盖、取消、向导、过期会话、清除及离线档案。真实程序止于选择登录方式，不访问线上授权服务。cargo test --locked auth:: 另测本机 HTTP 请求链。

文档脚本校验内部链接、两份教程命令对等和可执行程序参数解析，并在一次性目录内运行离线账号、启动预演、配置、备份恢复、删除拒绝和非 TTY。网络/破坏性示例只检查参数，不访问真实服务；外部网址只做格式检查。

过程包括：授权失败、角色切换与令牌隔离、Esc/取消与终端恢复、篡改拒绝、模拟 Java 参数，CurseForge 四类安装/权限/损坏/冲突、实际 TUI 登录与检索，以及下载 403 → F5 重试 → c 取消 → 待重新进入后检查 SHA-1。图像为从 PTY 捕捉的 ANSI 字节按终端格栅渲染，不是 UI 设计稿；同名 TXT 为文字层，ANSI 为原始帧。不要直接把来源不明的 ANSI 回放到敏感终端。

## 基准

同一台机器上分别构建未改动的基线和候选 Release，只替换测试参数中的二进制路径，测试脚本保持一致。样本为同机回环，不是公网或真实 Mojang/镜像带宽。默认使用每次请求 60 ms 延迟、每 64 KiB 再等 4 ms 的 8 MiB 响应流；断流仅首个数据请求在 512 KiB 后中断，镜像场景走真实 .mrpack 导入并使首源返回 503。每组报告原始耗时、请求及 Range 值、峰值处理数和落盘摘要状态。p50 取中位数，p95 取按升序排列的第 ceil(0.95×n) 个值。

    python3 tools/bench_download.py target/release/hot-rs-launcher --repeat 10 --scenarios normal drop ignore mirror
    python3 tools/bench_download.py target/release/hot-rs-launcher --repeat 1 --scenarios normal --limit 4M
    python3 tools/bench_download.py target/release/hot-rs-launcher --repeat 2 --scenarios normal drop --single
    python3 tools/bench_download.py target/release/hot-rs-launcher --repeat 1 --scenarios bad-range blocked corrupt throttle postpone
    python3 tools/bench_tui.py target/release/hot-rs-launcher --repeat 40 --idle-windows 3

基线没有增强的异常响应处理，故只对其运行首条和最后一条作性能比较。录制 116×34 真 PTY 首个完整刷新结束标记，进程是新进程，文件系统缓存未人为清空。测一次版本页切换、240 项列表连续五次下移；空闲输出是在第一轮进程预热 3.25 秒后分 3 个约 2 秒窗口统计，读取 /proc 中主进程的 CPU 与 RSS，不包括终端模拟器、模拟服务器、JVM 或系统显示开销。共享云机长尾会波动。每次运行的原始结果应单独保存，不把空闲 CPU 的 0 tick 解读为“绝对零占用”。

## 补全与操作中心

    python3 tools/replay_completions.py target/release/hot-rs-launcher
    python3 tools/replay_workbench.py target/release/hot-rs-launcher

第一条在临时目录中验证中文实例名和含空格的路径，逐个调用 PATH 中的 Bash、Zsh、Fish、pwsh 和 Elvish，缺少的 Shell 会显示 SKIP。第二条用 Linux PTY 验证 F2、F3、Tab 选值、命令失败后的参数保留和本地回调拒绝流程。两条命令都不改写用户的 Shell 配置。

## 风险与边界

旧 Windows CI 的两个故障见 [历史运行](https://github.com/Hotsteel2901/mc_rs_cli_launcher/actions/runs/47504597655)。修正混用 Unix 空格转义与 Windows 驱动器路径时的切分，并让测试服务器读取完整 HTTP 请求体、对本机回环地址绕过环境代理、回收线程。后续的 [623fe21 三平台构建](https://github.com/Hotsteel2901/mc_rs_cli_launcher/actions/runs/48971536360) 已通过这些用例；这不是当前未提交改动的 CI 结果。实际微软端授权、Ely.by 登入、官方 CurseForge 密钥联调、系统钥匙串真实桌面环境、启动游戏、加载器安装器与公网测速也须在获准环境中另验。
