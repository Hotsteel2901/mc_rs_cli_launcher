<p align="center">
  <img src="icon.png" alt="Hot-RS-Launcher" width="140" />
</p>

# Hot-RS-Launcher

**Select an instance** with `hot-rs-launcher select` or F6. Use `select ID` to persist a local instance per game directory, `select --json` to inspect it and `select --reset` to clear it. Launch, mods, content, settings and completion share this target. An explicit `-v ID` overrides it for one operation. On the Versions page press v to select, m for mods or w for content. F7 edits instance launch settings and F8 edits game options.

**F2 · All actions** opens a searchable list and option editor. F3 switches between common and all options. Enter edits or toggles, Tab completes values, Del clears, F4 adds the active version and F10 reviews. Press F10 again to run the CLI in the current game directory. Enter returns and refreshes. Switch instances with ↑↓ on the dashboard. Register `http://localhost` for automatic browser sign-in.

[简体中文](README.md) · **[Full English guide](docs/USER-GUIDE.en.md)** · **[中文使用教程](docs/USER-GUIDE.zh-CN.md)** · [Verification](docs/REPRODUCE.md)

A Rust launcher for Minecraft Java Edition. Use normal commands and JSON in scripts or open the keyboard-first Ratatui interface in the same executable. No launcher GUI or WebView.

![Terminal dashboard showing the active instance, required and detected Java, account and shortcuts](docs/images/dashboard-en.png)

*Actual Linux PTY using a temporary workspace and synthetic offline profile. Press n to download, 5 for accounts, ? for help.*

## Build and start

Install stable Rust, Cargo and a native build toolchain. From the source root:

```sh
cargo build --release --locked
./target/release/hot-rs-launcher --help
./target/release/hot-rs-launcher tui --lang en --mode guided --dir ./minecraft
```

Windows: use `.\target\release\hot-rs-launcher.exe`. For commands below, put the executable on PATH or use the actual build path. The default game directory is beside the executable. Use a dedicated, writable `--dir` consistently.

## A local walkthrough

```sh
hot-rs-launcher offline Pixel --dir ./minecraft
hot-rs-launcher download -v 1.21.4 --dir ./minecraft
hot-rs-launcher list-installed --json --dir ./minecraft
hot-rs-launcher list-java --dir ./minecraft
hot-rs-launcher play -v 1.21.4 --dry-run --dir ./minecraft
```

The download needs network access. Review the Java requirement and preview before removing `--dry-run`. Offline profiles do not grant game ownership or access to authenticated servers.

## Find your workflow

|Goal|Where to start|
|---|---|
|Microsoft|Press **5 → m** for setup if needed, or **5 → i** to manage the ID. Save an approved public application UUID with `microsoft-client CLIENT_UUID --dir ./minecraft`. Runtime `MC_LAUNCHER_CLIENT_ID` overrides the saved ID, then the build default. Invalid overrides block fallback. `login --check --json --dir ./minecraft` is a local syntax check, not approval or ownership. See [setup, Fish and recovery](docs/USER-GUIDE.en.md).|
|External identities|On 2 select an instance with v. Use 5 → y to bind, Y to unbind. Only use a trusted compatible provider. A pinned, verified authlib-injector is required; no Microsoft identity is created.|
|Java and instances|Select a Java executable in Settings (6) or manage runtimes in Tools (9). On Versions use K for overrides, B for backups and i for Fabric, Quilt, Forge or NeoForge.|
|Content|s browses Modrinth. Uppercase C on Dashboard, Mods or Content opens the terminal CurseForge selector. Provide an authorized API key via `MC_LAUNCHER_CF_API_KEY` at runtime. No guessed CDN URLs. Check dependencies manually for CurseForge.|
|Import and restore|Review dropped files before confirming. Check for missing files after modpack imports. Restore a backup in a separate workspace before overwriting an existing instance.|
|Maintenance|Doctor, logs, crash diagnostics, server status, speed tests and preview-first repair or cache pruning are available in the terminal.|

Use Tab / Shift+Tab to navigate, Ctrl+P or : for commands, ? or F1 for help. Use `--no-splash` to skip the intro or `--reduced-motion` for fewer animations. The minimum size is 52×16. Default terminal colors are available via `NO_COLOR`; 256-color output is supported. A running task can be hidden with j or cancelled with c. F5 retries a failed version download; fix permissions or wait out rate limits first.

**Script migration:** `remove-version` and `delete-version` require `--yes` to delete. First use `remove-version -v ID --dry-run --json`. Back up saves and verify the resolved path. Real sign-in, service permissions and game compatibility need separate validation on your own machine; loopback tests do not establish them.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo test --locked preview_dashboard_for_manual_review -- --ignored
```

## Shell completion

Put `hot-rs-launcher` on PATH. Run the matching line in your shell or add it to the shell profile. In Zsh, initialize completion with `autoload -Uz compinit && compinit` first if needed.

- Bash — `source <(hot-rs-launcher completions bash)`
- Zsh — `source <(hot-rs-launcher completions zsh)`
- Fish — `hot-rs-launcher completions fish | source`
- PowerShell — `hot-rs-launcher completions pwsh | Out-String | Invoke-Expression`
- Elvish — `eval (hot-rs-launcher completions elvish | slurp)`

Only load scripts from a trusted executable. Add `--output PATH` to save a script without overwriting existing files. Regenerate old static scripts after upgrading. Press Tab after `hot-rs-launcher --dir ./minecraft play -v ` or `hot-rs-launcher disable-mod -v 1.21.4 `. Completion uses local instances, cached download versions, mod state, worlds, packs, backups and bookmarks. Place the game directory and version before the cursor. No network or login is required.

See [the complete tutorial](docs/USER-GUIDE.en.md) for account setup, install and recovery examples. The [verification guide](docs/REPRODUCE.md) includes local HTTP and PTY replay commands. No third-party credentials are bundled.

[GitHub](https://github.com/Hotsteel2901/mc_rs_cli_launcher) · [Codeberg](https://codeberg.org/hotsteel/mc_rs_cli_launcher) · [GPL-3.0-only](LICENSE) · Hotsteel2901
