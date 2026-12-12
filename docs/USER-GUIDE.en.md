# Hot-RS-Launcher user guide

[简体中文](USER-GUIDE.zh-CN.md) · [Overview](../README.en.md) · [Key reference (中文)](TUI.md) · [Microsoft setup (中文)](MICROSOFT.md) · [Service notes (中文)](SERVICES.md)

Start in a new directory: **build → choose an identity → download → check Java → preview → play**. If you already have an instance, start at section 4. This is one Rust CLI. Its optional full-screen interface runs inside a terminal; the game itself needs a graphical environment.

## 1. Install from source

Use a recent stable Rust toolchain including Cargo, a linker and C/C++ build tools. On Windows use the matching MSVC build tools; on macOS use the command line developer tools. The first build fetches dependencies. If you already unpacked the source ZIP, skip the first two commands and work in the folder containing Cargo.toml.

```sh
git clone https://github.com/Hotsteel2901/mc_rs_cli_launcher.git
cd mc_rs_cli_launcher
cargo build --release --locked
./target/release/hot-rs-launcher --launcher-version
./target/release/hot-rs-launcher --help
```

In PowerShell use `.\target\release\hot-rs-launcher.exe`. Below, replace `hot-rs-launcher` with your executable path, or run `cargo install --path . --locked` and add Cargo’s bin directory to PATH. `-v` selects the Minecraft version or instance, not the launcher version.

**Choose a workspace.** By default, the game directory is `minecraft` next to the executable, not the working directory. All examples use `--dir ./minecraft` from the same writable working directory. If you move to another folder, pass the original absolute path in quotes. Start apart from your important saves and other launchers.

## 2. First run and controls

Use a UTF-8 monospace font and preferably a 96×28 or larger window. Choose the first command for English, the second for Chinese with reduced animation, or the line-based wizard.

```sh
hot-rs-launcher tui --lang en --mode guided --theme emerald --no-splash --dir ./minecraft
hot-rs-launcher tui --lang zh --mode standard --theme nord --reduced-motion --dir ./minecraft
hot-rs-launcher wizard --dir ./minecraft
```

|Goal|Controls|
|---|---|
|Navigate|1 Dashboard, 2 Versions, 3 Mods, 4 Content, 5 Accounts, 6 Settings, 7 Activity, 8 About, 9 Tools. Tab / Shift+Tab cycle pages.|
|Act and return|Enter activates the contextual action. Esc closes a dialog, leaves a filter or returns home. ? / F1 opens help. Scroll with arrows, PgUp/PgDn or Home/End. Ctrl+P or colon opens the command palette.|
|Choose an instance|2 → f filters by name, CJK text or loader. Enter keeps a filter and leaves input; Esc clears it. Use ↑↓ to highlight, v to make active, Enter to launch.|
|Manage a task|j shows/hides the drawer. c requests cancellation; wait for cleanup. F5 only retries failed version downloads. l opens Activity. Esc dismisses a finished job.|
|Quit|q or Ctrl+C. If a job is running, read the confirmation. Leave text input with Esc first.|

`guided` shows a four-step checklist; loaders are optional. `standard` includes stats and activity. `expert` shows the equivalent command and mirror data and skips the intro. Page 6 changes modes and themes: `emerald`, `catppuccin`, `tokyo`, `nord` or `classic`. `--no-splash` skips the intro for one session. Save preferences such as language and reduced motion with 6 → s to `launcher_tui.json` inside the workspace.

At least 52×16 cells are needed. Small windows emphasize the selected page and numbered targets. Narrow lists stack above details when height permits. A non-empty `NO_COLOR` uses terminal defaults. A 256-color terminal gets indexed shades; on limited terminals rely on text, brackets and emphasis. For pipes or `TERM=dumb` use normal CLI commands and supported JSON output instead of a full-screen session.

## 3. Choose an identity

**Offline profiles** are for local play or servers that explicitly allow them. They do not grant Microsoft entitlements. On Accounts press a, or run:

```sh
hot-rs-launcher offline Pixel --dir ./minecraft
hot-rs-launcher accounts --json --dir ./minecraft
```

**Microsoft for Java Edition.** Use an entitled personal account and an approved application. The application owner must support personal Microsoft accounts in [Entra registration](https://learn.microsoft.com/en-us/entra/identity-platform/scenario-desktop-app-registration), enable **Allow public client flows**, and meet Xbox and [Minecraft API review](https://help.minecraft.net/hc/en-us/articles/16254801392141-New-Java-Edition-Game-Service-API-Review-or-Application-Process) requirements. For browser login register the exact mobile/desktop redirect `https://login.microsoftonline.com/common/oauth2/nativeclient`. Copy **Application (client) ID** from the registration’s Overview in the [Entra admin center](https://entra.microsoft.com/). Never use an email, object ID, tenant ID, password, client secret or another launcher’s application. Reinstalling Forge or deleting accounts cannot resolve a missing or unapproved application.

**Fix a missing ID in the TUI.** Press **5 → m** to see setup if required, or **5 → i** at any time. Use ↑↓ or End to read the guide. Press Enter, paste the UUID and press Enter to save. Ctrl+U clears the masked field. Esc cancels. Replacing an existing ID requires confirmation. Saving does not sign you in; press m to select a method. Use 5 → i → x and confirm to clear only the local ID. For an expired session restore the original ID or sign in again after changing apps. Press a to create a local offline profile explicitly. It becomes the default without deleting the Microsoft account. For a new profile `wizard` offers 2 browser, 4 device code, 5 setup only, and defaults to 3 skip.

**Equivalent CLI.** Replace `CLIENT_UUID` with the approved value. Use the same `--dir` as the TUI. If the TUI uses its default, omit `--dir` throughout; the default is `minecraft` beside the executable. The first command saves, the second reports the source only. Replacing a saved ID requires `--yes`. Use `microsoft-client --reset` only to clear it.

```sh
hot-rs-launcher microsoft-client CLIENT_UUID --dir ./minecraft
hot-rs-launcher microsoft-client --json --dir ./minecraft
```

**Priority:** runtime `MC_LAUNCHER_CLIENT_ID` > `launcher_microsoft_client_id.txt` under this game directory > build-time `HOT_RS_MICROSOFT_CLIENT_ID`. An empty or invalid override blocks fallback. For a temporary Fish override use `set -gx MC_LAUNCHER_CLIENT_ID 'CLIENT_UUID'`. To save locally instead, run `set -e MC_LAUNCHER_CLIENT_ID` and reopen the launcher first. This prevents silently writing a shadowed setting. Check, sign in and verify with the following commands.

```sh
hot-rs-launcher login --device-code --check --json --dir ./minecraft
hot-rs-launcher login --device-code --dir ./minecraft
hot-rs-launcher accounts --json --dir ./minecraft
```

1. The first command is local syntax validation only. `registration_verified=false` is expected and says nothing about approval.
2. Start the second command, or press 5 → m and choose device code. Only in a session you started, follow the returned Microsoft URL, check the app and account, then enter the code on Microsoft’s site. Do not share codes or credentials. Esc / Ctrl+C cancels; an in-flight network call may have to time out.
3. Getting a code is not success. Xbox user authentication, XSTS, Minecraft token, Java ownership, Profile and secure storage must all succeed. Check the third command, launch, then verify refresh after expiry. For browser authentication omit `--device-code`; paste the complete redirect URL only into the same process’s hidden prompt. This flow validates state and PKCE.
4. Tokens use the system credential service first. The opt-in encrypted file fallback stores its key alongside ciphertext; it cannot protect a copied directory. Never share account files, sign-in screenshots, game arguments or raw logs. After changing applications, sign in again rather than moving refresh tokens.

**External providers.** Install an instance first (section 4). Use only a trusted, explicitly compatible server. Check the pinned build and [authlib-injector specification](https://github.com/yushijinhun/authlib-injector/blob/develop/wiki/src/en/launcher-technical-specification.md). The last command below is only for later sign-out and revocation.

```sh
hot-rs-launcher install-injector --dir ./minecraft
hot-rs-launcher login-yggdrasil -v 1.21.4 --dir ./minecraft
hot-rs-launcher accounts --json --dir ./minecraft
hot-rs-launcher logout-yggdrasil -v 1.21.4 --revoke --dir ./minecraft
```

On page 5 use y to bind, Y to unbind. Enter a trusted HTTPS API root or `ely.by`. Check the full server address before confirming, use that provider’s own password, then choose a character. Never use your Microsoft password. Ely.by has distinct sign-in and game-agent endpoints; follow [its 2FA protocol](https://docs.ely.by/en/minecraft-auth.html) and use `password:code` only in the hidden prompt. The account applies to that instance, is not a global default and confers no Microsoft entitlement. Before starting, the launcher verifies the SHA-256 of [build 56, 1.2.8](https://authlib-injector.yushi.moe/artifact/56/authlib-injector-1.2.8.jar): `9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10`. Omit `--revoke` for local unbinding only. Unbind before switching provider, renaming or removing. Copies do not inherit bindings.

## 4. Download, select Java and launch

`1.21.4` is an example, not a claim about the newest release. Keep automatic routing or use either `--official` or `--bmcl`. Try `--max-speed 5M` on a shared connection, or `--no-chunked` to diagnose a proxy or server that mishandles Range.

```sh
hot-rs-launcher list-versions --dir ./minecraft
hot-rs-launcher download -v 1.21.4 --threads 8 --dir ./minecraft
hot-rs-launcher list-installed --json --dir ./minecraft
hot-rs-launcher list-java --dir ./minecraft
hot-rs-launcher play -v 1.21.4 --ram 4G --dry-run --dir ./minecraft
hot-rs-launcher play -v 1.21.4 --ram 4G --dir ./minecraft
```

On page 1 press n, choose a release or snapshot and confirm its ID. Once listed, compare “Java needs” (version metadata) with “found” (current probe); an instance override or managed runtime can change the final selection. Use page 9 to install an available runtime, or run `hot-rs-launcher install-java --java-major 21 --dir ./minecraft` when appropriate. Select the executable on page 6 or pass `--java`. A major version alone cannot guarantee loader compatibility. A dry run does not start the game or verify real authorization. Leave enough memory for the OS; 4G is an example.

## 5. Instances and loaders

Make a test copy before modifying a working installation. Below is the Fabric route. Vanilla needs no loader. Alternatives are `install-quilt`, `install-forge` and `install-neoforge` with their matching play switches. Close the game before changing files. Check loader compatibility and trust before installing code.

```sh
hot-rs-launcher copy-version -v 1.21.4 --name workshop --dir ./minecraft
hot-rs-launcher config -v workshop --ram 4G --notes "Test instance" --dir ./minecraft
hot-rs-launcher config -v workshop --json --dir ./minecraft
hot-rs-launcher install-fabric -v 1.21.4 --dir ./minecraft
hot-rs-launcher play -v 1.21.4 --fabric --dry-run --dir ./minecraft
```

Only the copy gets the example settings. The Fabric commands explicitly target `1.21.4`. Settings live in `versions/INSTANCE/instance.json`; `config -v workshop --reset` clears overrides. On page 2 use v to activate, K to edit, i for a loader, R to rename and B to back up. Highlighting a row does not activate it.

## 6. Find and install content

### Modrinth

Search, inspect files and dependencies, then decide whether to install. Stop if the example project has no compatible file. From Mods press s, Tab to results, Enter for details, ↑↓ for files, R for the recommendation, m/l/c/s/a for filters or sorting, d/g to inspect dependencies and Esc to return.

```sh
hot-rs-launcher search sodium -v 1.21.4 --loader fabric --dir ./minecraft
hot-rs-launcher detail sodium -v 1.21.4 --loader fabric --dir ./minecraft
hot-rs-launcher install-mod sodium -v 1.21.4 --loader fabric --dir ./minecraft
hot-rs-launcher list-mods -v 1.21.4 --json --dir ./minecraft
hot-rs-launcher update-mods -v 1.21.4 --dir ./minecraft
```

`--mod-version` identifies a Modrinth version. `install-mod --yes` may install required dependencies automatically. Preview updates first, back up, then consider `--apply`. Other searches include `search-resourcepacks`, `search-shaders`, `search-datapacks` and `search-modpacks`. Shaders require a compatible renderer.

### CurseForge

Obtain authorized access through the [official API](https://docs.curseforge.com/rest-api/). Inject `MC_LAUNCHER_CF_API_KEY` or `CURSEFORGE_API_KEY` at runtime from a credential manager, not in shell arguments, screenshots, source control or a distributed binary. Replace PROJECT_ID and FILE_ID with different numeric IDs from the results. The final command installs a file; check distribution and dependencies before confirming.

```sh
hot-rs-launcher cf-search sodium -v 1.21.4 --loader fabric --page 1 --limit 10 --json --dir ./minecraft
hot-rs-launcher cf-search --browse --cf-kind resourcepacks -v 1.21.4 --dir ./minecraft
hot-rs-launcher cf-detail PROJECT_ID -v 1.21.4 --loader fabric --json --dir ./minecraft
hot-rs-launcher cf-detail PROJECT_ID -v 1.21.4 --loader fabric --install --mod-version FILE_ID --yes --dir ./minecraft
```

Press uppercase C on Dashboard, Mods or Content. In the line-based selector choose a class, type a query or * to browse, follow the filters, use n/p for pages, then pick a project and exact file. Confirm explicitly or cancel to return. Classes: `mods`, `resourcepacks`, `shaders`, `modpacks`. Give a modpack a fresh `--name`. Required projects are reported but not installed automatically. If distribution is disabled or a URL or integrity metadata is missing, follow the authorized project page only. Never invent a CDN URL. Existing files, bad hashes, damaged archives and unsupported hard links stop publication.

## 7. Import, saves and backups

Close the game first. Substitute your local paths; quote spaces. Drop files into a compatible terminal, review the preview and confirm, or type paths instead. Import preview identifies files without proving upstream availability.

```sh
hot-rs-launcher import "./Downloads/Pack One.mrpack" --dry-run --dir ./minecraft
hot-rs-launcher import-modpack "./Downloads/Pack One.mrpack" --name pack-one --dir ./minecraft
hot-rs-launcher list-saves -v 1.21.4 --json --dir ./minecraft
hot-rs-launcher backup-save "My World" -v 1.21.4 --dir ./minecraft
hot-rs-launcher backup -v 1.21.4 --with-mods --dir ./minecraft
hot-rs-launcher list-backups --json --dir ./minecraft
```

Also preview traditional ZIP packs with `import`. Check `MISSING_FILES.txt` and use `--manual-dir` for authorized files you have obtained separately. Confirm loaders and missing entries before play. On page 4 press t to cycle saves, resource packs and shaders; i imports. Enter backs up a save; Space toggles a pack or shader.

Backups live under `backups/`. An instance backup covers saves, config, options.txt, servers.dat and instance/version metadata. Include mods with `--with-mods`. This is not a full image: it does not include a complete client, every dependency, accounts or all resource packs. Keep another copy on a different drive and save custom files separately. Restore into a new workspace with the original ID first, restore game files and loaders as needed, and inspect the saves. Restoring over an existing directory can replace files. Substitute the actual backup filename for NAME.zip.

```sh
hot-rs-launcher restore-backup "./minecraft/backups/NAME.zip" --dir ./restore-check
hot-rs-launcher remove-version -v workshop --keep-saves --dry-run --json --dir ./minecraft
```

The second command **only previews** removal. After checking the target, backup and preservation flags, replace `--dry-run --json` with `--yes` only if deletion is intended. The `delete-version` alias also requires confirmation. Add `--keep-mods` if needed. Do not work around directory protection. Unbind external accounts first.

## 8. Troubleshooting, maintenance and scripts

Inspect the results first, without `--yes`. `doctor` can make network checks and `repair --deep` reads many files. Confirm repair or pruning only after reviewing the changes and your backup.

```sh
hot-rs-launcher doctor --json --dir ./minecraft
hot-rs-launcher logs -v 1.21.4 --errors --lines 80 --dir ./minecraft
hot-rs-launcher diagnose -v 1.21.4 --dir ./minecraft
hot-rs-launcher repair --deep --dir ./minecraft
hot-rs-launcher prune --dir ./minecraft
```

|Symptom|First checks|
|---|---|
|Missing profile or instance|Compare absolute `--dir` paths, `list-installed --json` and `accounts --json`. Clear any active filter.|
|Keys seem ignored|Resize to at least 52×16. Leave text entry, selector or help. Check that both input and output are terminals; choose a CJK-capable font.|
|Microsoft login fails|At config check the application UUID. AADSTS7000218 suggests a public client setting; 50011 suggests the redirect. For xsts check Xbox profile and family permissions. For ownership/profile confirm Java entitlement and character setup. Never share raw credentials.|
|External launch fails|Verify instance binding, provider and pinned JAR digest. Do not mix other Java agents, replace UUIDs or skip verification.|
|403 / 429 / bad hash|Check permissions and source for 403. Wait for the server’s retry window for 429. Stop on digest mismatch. Use l for Activity instead of repeatedly pressing F5.|
|Loader or mod crash|Start from a working backup, check Java, loader and game versions, then disable recent mods one at a time. Remove identities, paths, addresses and tokens before sharing logs.|

Scripts should pin the directory and version, check the exit status, then parse stdout only on commands supporting `--json`. Do not drive `tui`, `wizard` or interactive authentication without a terminal. Linux CLI, PTY, synthetic HTTP and simulated Java coverage is not evidence of a real Microsoft or Ely.by login, a live CurseForge key, a playable game or all-platform success. See [reproduction commands](REPRODUCE.md).
