//! Black-box tests: no Microsoft account, keychain or Internet required.
use std::process::{Command, Output};
fn run(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hot-rs-launcher"))
        .args(args)
        .arg("--dir")
        .arg(dir)
        .env("NO_COLOR", "1")
        .output()
        .unwrap()
}
#[test]
fn offline_account_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let result = run(dir.path(), &["offline", "Steve"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let accounts = run(dir.path(), &["accounts"]);
    assert!(accounts.status.success());
    assert!(String::from_utf8_lossy(&accounts.stdout).contains("Steve"));
    assert!(run(dir.path(), &["logout"]).status.success());
    let accounts = run(dir.path(), &["accounts"]);
    assert!(String::from_utf8_lossy(&accounts.stdout).contains("No accounts saved"));
}
#[test]
fn invalid_input_does_not_create_game_directory() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("not-created");
    for args in [
        vec!["play", "--threads", "0"],
        vec!["play", "--fabric", "--forge"],
        vec!["download", "-v", "../../outside"],
    ] {
        assert!(!run(&game, &args).status.success());
    }
    assert!(!game.exists());
}
#[test]
fn help_and_listing_work_without_network_or_java() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["--help"],
        vec!["--launcher-version"],
        vec!["list-installed"],
        vec!["accounts"],
        vec!["list-mods", "-v", "1.21.4"],
    ] {
        assert!(run(dir.path(), &args).status.success());
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
#[test]
fn about_lists_author_and_both_repositories() {
    let dir = tempfile::tempdir().unwrap();
    let result = run(dir.path(), &["--about"]);
    assert!(result.status.success());
    let text = String::from_utf8_lossy(&result.stdout);
    assert!(text.contains("Hot-RS-Launcher"), "{text}");
    assert!(text.contains("Hotsteel2901"), "{text}");
    assert!(
        text.contains("github.com/Hotsteel2901/mc_rs_cli_launcher"),
        "{text}"
    );
    assert!(
        text.contains("codeberg.org/hotsteel/mc_rs_cli_launcher"),
        "{text}"
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn corrupt_accounts_are_reported_without_overwriting() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("launcher_accounts.json");
    std::fs::write(&file, "broken json").unwrap();
    assert!(!run(dir.path(), &["offline", "Steve"]).status.success());
    assert_eq!(std::fs::read_to_string(file).unwrap(), "broken json");
}

#[test]
fn tui_refuses_a_pipe_instead_of_hanging() {
    let dir = tempfile::tempdir().unwrap();
    let result = run(dir.path(), &["tui"]);
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("interactive terminal"),
        "unexpected stderr: {stderr}"
    );
    assert!(!dir.path().join("launcher_tui.json").exists());
}

#[cfg(unix)]
#[test]
fn cached_game_launch_uses_absolute_paths_custom_resolution_and_child_exit_code() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let game = root.path().join("game with spaces");
    let version = game.join("versions/test-version");
    std::fs::create_dir_all(&version).unwrap();
    let mut jar =
        zip::ZipWriter::new(std::fs::File::create(version.join("test-version.jar")).unwrap());
    jar.start_file("fixture.txt", zip::write::FileOptions::default())
        .unwrap();
    jar.write_all(b"fixture, not a real Minecraft client")
        .unwrap();
    jar.finish().unwrap();
    let metadata = serde_json::json!({
        "id":"test-version","type":"release","mainClass":"TestMain","libraries":[],
        "downloads":{"client":{"url":"http://127.0.0.1:1/unreachable"}},
        "javaVersion":{"majorVersion":17},
        "arguments":{"game":["--username","${auth_player_name}","--gameDir","${game_directory}",
            {"rules":[{"action":"allow","features":{"has_custom_resolution":true}}],
             "value":["--width","${resolution_width}","--height","${resolution_height}"]}]}
    });
    std::fs::write(version.join("test-version.json"), metadata.to_string()).unwrap();
    assert!(run(&game, &["offline", "Steve"]).status.success());
    let java = root.path().join("fake java");
    std::fs::write(&java, "#!/bin/sh\nif [ \"$1\" = '-version' ]; then echo 'openjdk version \"17.0.1\"' >&2; exit 0; fi\nprintf '%s\\n' \"$@\" > launch-args.txt\npwd > launch-cwd.txt\nexit 7\n").unwrap();
    std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o700)).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_hot-rs-launcher"))
        .args([
            "play",
            "-v",
            "test-version",
            "--dir",
            "game with spaces",
            "--ram",
            "2G",
            "--width",
            "1024",
            "--height",
            "600",
            "--java",
        ])
        .arg(&java)
        .current_dir(root.path())
        .output()
        .unwrap();
    assert_eq!(
        result.status.code(),
        Some(7),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let args = std::fs::read_to_string(version.join("launch-args.txt")).unwrap();
    assert!(args.contains("-Xmx2048M\n"));
    assert!(args.contains("--username\nSteve\n"));
    assert!(args.contains("--width\n1024\n--height\n600\n"));
    assert!(args.contains(game.canonicalize().unwrap().to_str().unwrap()));
    assert!(!args.contains("${"));
    assert_eq!(
        std::fs::read_to_string(version.join("launch-cwd.txt"))
            .unwrap()
            .trim(),
        version.canonicalize().unwrap().to_str().unwrap()
    );
}

/// A minimal installed instance: version json, jar and (optionally) saves/mods.
fn make_instance(game: &std::path::Path, id: &str) {
    let dir = game.join("versions").join(id);
    std::fs::create_dir_all(dir.join("saves").join("world")).unwrap();
    std::fs::write(dir.join("saves").join("world").join("level.dat"), b"level").unwrap();
    std::fs::create_dir_all(dir.join("mods")).unwrap();
    std::fs::write(dir.join("mods").join("example.jar"), b"jar").unwrap();
    let metadata = serde_json::json!({
        "id": id, "type": "release", "mainClass": "TestMain", "libraries": [],
        "downloads": {"client": {"url": "http://127.0.0.1:1/unreachable"}},
        "javaVersion": {"majorVersion": 17}
    });
    std::fs::write(dir.join(format!("{id}.json")), metadata.to_string()).unwrap();
    std::fs::write(dir.join(format!("{id}.jar")), b"jar").unwrap();
}

#[test]
fn instance_lifecycle_commands_work_offline() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");

    assert!(run(
        &game,
        &["rename-version", "-v", "1.21.4", "--name", "my-pack"]
    )
    .status
    .success());
    assert!(game.join("versions/my-pack/my-pack.json").is_file());
    assert!(!game.join("versions/1.21.4").exists());

    assert!(run(
        &game,
        &["copy-version", "-v", "my-pack", "--name", "copy-pack"]
    )
    .status
    .success());
    assert!(game.join("versions/copy-pack/copy-pack.json").is_file());

    let removed = run(
        &game,
        &["remove-version", "--yes", "-v", "copy-pack", "--keep-saves"],
    );
    assert!(removed.status.success());
    assert!(String::from_utf8_lossy(&removed.stdout).contains("kept"));
    assert!(game
        .join("versions/copy-pack/saves/world/level.dat")
        .is_file());
    assert!(!game.join("versions/copy-pack/copy-pack.json").exists());

    assert!(run(&game, &["remove-version", "--yes", "-v", "my-pack"])
        .status
        .success());
    assert!(!game.join("versions/my-pack").exists());
    assert!(!run(&game, &["remove-version", "--yes", "-v", "missing"])
        .status
        .success());
    assert!(!run(&game, &["rename-version", "-v", "copy-pack"])
        .status
        .success());
}

#[test]
fn modpack_and_backup_round_trip_works_offline() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    // No network: the exported pack must contain no Modrinth lookups.
    std::fs::remove_file(game.join("versions/1.21.4/mods/example.jar")).unwrap();

    let pack = dir.path().join("pack.mrpack");
    let exported = run(
        &game,
        &[
            "export-modpack",
            "-v",
            "1.21.4",
            "-o",
            pack.to_str().unwrap(),
        ],
    );
    assert!(
        exported.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&exported.stderr)
    );
    assert!(pack.is_file());

    let imported = run(
        &game,
        &[
            "import-modpack",
            pack.to_str().unwrap(),
            "--name",
            "imported",
        ],
    );
    assert!(
        imported.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&imported.stderr)
    );
    assert!(game.join("versions/imported/imported.json").is_file());

    assert!(run(&game, &["backup", "-v", "1.21.4"]).status.success());
    let listed = run(&game, &["list-backups"]);
    assert!(listed.status.success());
    assert!(String::from_utf8_lossy(&listed.stdout).contains("1.21.4"));
    let archive = std::fs::read_dir(game.join("backups"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "zip"))
        .expect("backup archive");
    std::fs::remove_file(game.join("versions/1.21.4/saves/world/level.dat")).unwrap();
    let restored = run(&game, &["restore-backup", archive.to_str().unwrap()]);
    assert!(
        restored.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&restored.stderr)
    );
    assert!(game.join("versions/1.21.4/saves/world/level.dat").is_file());
}

#[test]
fn diagnose_reports_crash_reports_offline() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    let reports = game.join("versions/1.21.4/crash-reports");
    std::fs::create_dir_all(&reports).unwrap();
    std::fs::write(
        reports.join("crash-test.txt"),
        "Description: Test crash\njava.lang.OutOfMemoryError: Java heap space\n",
    )
    .unwrap();
    let result = run(&game, &["diagnose", "-v", "1.21.4"]);
    assert!(result.status.success());
    let output = String::from_utf8_lossy(&result.stdout);
    assert!(output.contains("内存不足"), "{output}");
    let empty = run(&game, &["diagnose", "-v", "my-pack"]);
    assert!(empty.status.success());
    assert!(String::from_utf8_lossy(&empty.stdout).contains("No crash report"));

    let json = run(&game, &["diagnose", "-v", "1.21.4", "--json"]);
    assert!(json.status.success());
    let value: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert!(value["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|finding| finding["title"].as_str().unwrap_or("").contains("内存")));
}

#[test]
fn content_commands_manage_worlds_and_resource_packs_offline() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    let version = game.join("versions/1.21.4");
    let packs = version.join("resourcepacks");
    std::fs::create_dir_all(&packs).unwrap();
    {
        use std::io::Write;
        let file = std::fs::File::create(packs.join("Pack.zip")).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("pack.mcmeta", zip::write::FileOptions::default())
            .unwrap();
        zip.write_all(b"{\"pack\":{\"pack_format\":15,\"description\":\"Test pack\"}}")
            .unwrap();
        zip.finish().unwrap();
    }
    std::fs::write(
        version.join("options.txt"),
        b"renderDistance:12\nresourcePacks:[\"file/Pack.zip\",\"vanilla\"]\n",
    )
    .unwrap();

    let saves = run(&game, &["list-saves", "-v", "1.21.4", "--json"]);
    assert!(
        saves.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&saves.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&saves.stdout).unwrap();
    assert_eq!(value["saves"][0]["folder"], "world");

    // Without -v the auto-detected version must not pollute JSON output.
    let auto = run(&game, &["list-saves", "--json"]);
    assert!(auto.status.success());
    let value: serde_json::Value = serde_json::from_slice(&auto.stdout).unwrap();
    assert_eq!(value["instance"], "1.21.4");
    assert_eq!(value["saves"][0]["name"], "world");

    let listed = run(&game, &["list-resourcepacks", "-v", "1.21.4", "--json"]);
    assert!(listed.status.success());
    let value: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(value["resourcepacks"][0]["file"], "Pack.zip");
    assert_eq!(value["resourcepacks"][0]["enabled"], true);
    assert_eq!(value["resourcepacks"][0]["pack_format"], 15);

    let source = dir.path().join("imported-pack.zip");
    std::fs::copy(packs.join("Pack.zip"), &source).unwrap();
    let imported_pack = run(
        &game,
        &[
            "import-resourcepack",
            source.to_str().unwrap(),
            "-v",
            "1.21.4",
        ],
    );
    assert!(
        imported_pack.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&imported_pack.stderr)
    );
    assert!(packs.join("imported-pack.zip").is_file());

    let archive = dir.path().join("world.zip");
    let backup = run(
        &game,
        &[
            "backup-save",
            "world",
            "-o",
            archive.to_str().unwrap(),
            "-v",
            "1.21.4",
        ],
    );
    assert!(
        backup.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&backup.stderr)
    );
    assert!(archive.is_file());

    assert!(!run(&game, &["delete-save", "world", "-v", "1.21.4"])
        .status
        .success());
    let deleted = run(&game, &["delete-save", "world", "-v", "1.21.4", "--yes"]);
    assert!(deleted.status.success());
    assert!(!version.join("saves/world").exists());

    let imported = run(
        &game,
        &[
            "import-save",
            archive.to_str().unwrap(),
            "--name",
            "Restored",
            "-v",
            "1.21.4",
        ],
    );
    assert!(
        imported.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&imported.stderr)
    );
    assert!(version.join("saves/Restored/level.dat").is_file());

    let disabled = run(&game, &["disable-resourcepack", "Pack.zip", "-v", "1.21.4"]);
    assert!(disabled.status.success());
    let options = std::fs::read_to_string(version.join("options.txt")).unwrap();
    assert!(!options.contains("file/Pack.zip"));
    assert!(options.contains("renderDistance:12"));
    let enabled = run(&game, &["enable-resourcepack", "Pack.zip", "-v", "1.21.4"]);
    assert!(enabled.status.success());
    let options = std::fs::read_to_string(version.join("options.txt")).unwrap();
    assert!(options.contains("file/Pack.zip"));

    assert!(
        !run(&game, &["delete-resourcepack", "Pack.zip", "-v", "1.21.4"])
            .status
            .success()
    );
    let removed = run(
        &game,
        &["delete-resourcepack", "Pack.zip", "-v", "1.21.4", "--yes"],
    );
    assert!(removed.status.success());
    assert!(!packs.join("Pack.zip").exists());
}

#[test]
fn shader_management_commands_work_offline() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    let version = game.join("versions/1.21.4");
    let shaders = version.join("shaderpacks");
    std::fs::create_dir_all(&shaders).unwrap();
    {
        use std::io::Write;
        let file = std::fs::File::create(shaders.join("TestShader.zip")).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(
            "shaders/shaders.properties",
            zip::write::FileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"profile.MEDIUM=\n").unwrap();
        zip.finish().unwrap();
    }
    std::fs::write(
        version.join("options.txt"),
        b"renderDistance:12\nshaderPack:TestShader.zip\n",
    )
    .unwrap();

    let listed = run(&game, &["list-shaders", "-v", "1.21.4", "--json"]);
    assert!(
        listed.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(value["shaders"][0]["file"], "TestShader.zip");
    assert_eq!(value["shaders"][0]["enabled"], true);
    assert_eq!(value["loaders"]["iris"], false);

    assert!(run(&game, &["disable-shader", "-v", "1.21.4"])
        .status
        .success());
    let options = std::fs::read_to_string(version.join("options.txt")).unwrap();
    assert!(options.contains("shaderPack:OFF"));
    assert!(options.contains("renderDistance:12"));

    assert!(
        run(&game, &["enable-shader", "TestShader.zip", "-v", "1.21.4"])
            .status
            .success()
    );
    let options = std::fs::read_to_string(version.join("options.txt")).unwrap();
    assert!(options.contains("shaderPack:TestShader.zip"));

    let source = dir.path().join("ImportedShader.zip");
    std::fs::copy(shaders.join("TestShader.zip"), &source).unwrap();
    let imported = run(
        &game,
        &["import-shader", source.to_str().unwrap(), "-v", "1.21.4"],
    );
    assert!(
        imported.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&imported.stderr)
    );
    assert!(shaders.join("ImportedShader.zip").is_file());

    assert!(!run(
        &game,
        &["delete-shader", "ImportedShader.zip", "-v", "1.21.4"]
    )
    .status
    .success());
    let removed = run(
        &game,
        &[
            "delete-shader",
            "ImportedShader.zip",
            "-v",
            "1.21.4",
            "--yes",
        ],
    );
    assert!(removed.status.success());
    assert!(!shaders.join("ImportedShader.zip").exists());
}

#[cfg(unix)]
#[test]
fn dry_run_prints_the_command_without_starting_the_game() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let game = root.path().join("game");
    make_instance(&game, "test-version");
    {
        use std::io::Write;
        let jar_path = game.join("versions/test-version/test-version.jar");
        let mut jar = zip::ZipWriter::new(std::fs::File::create(&jar_path).unwrap());
        jar.start_file("fixture.txt", zip::write::FileOptions::default())
            .unwrap();
        jar.write_all(b"fixture").unwrap();
        jar.finish().unwrap();
    }
    let java = root.path().join("fake-java");
    std::fs::write(
        &java,
        "#!/bin/sh\nif [ \"$1\" = '-version' ]; then echo 'openjdk version \"17.0.1\"' >&2; exit 0; fi\nprintf '%s\\n' \"$@\" > launch-args.txt\nexit 7\n",
    )
    .unwrap();
    std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o700)).unwrap();

    let result = Command::new(env!("CARGO_BIN_EXE_hot-rs-launcher"))
        .args([
            "play",
            "-v",
            "test-version",
            "--dir",
            game.to_str().unwrap(),
            "--java",
            java.to_str().unwrap(),
            "--ram",
            "2G",
            "--jvm-args",
            "-Dfoo=bar",
            "--gc",
            "g1",
            "--server",
            "mc.example.com:25565",
            "--fullscreen",
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&result.stderr)
    );
    let output = String::from_utf8_lossy(&result.stdout);
    for expected in [
        "-Xmx2048M",
        "-Dfoo=bar",
        "-XX:+UseG1GC",
        "--server",
        "mc.example.com",
        "--port",
        "25565",
        "--fullscreen",
    ] {
        assert!(output.contains(expected), "missing {expected} in {output}");
    }
    assert!(!game.join("versions/test-version/launch-args.txt").exists());
}

fn run_env(dir: &std::path::Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hot-rs-launcher"));
    command
        .args(args)
        .arg("--dir")
        .arg(dir)
        .env("NO_COLOR", "1");
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().unwrap()
}

#[test]
fn doctor_reports_environment_without_network_or_keychain() {
    let dir = tempfile::tempdir().unwrap();
    let result = run_env(
        dir.path(),
        &["doctor", "--json"],
        &[("MC_LAUNCHER_NO_NETWORK", "1")],
    );
    assert!(
        result.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&result.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["ok"], true);
    let checks = value["checks"].as_array().unwrap();
    assert!(checks
        .iter()
        .any(|check| check["name"] == "Directory writable" && check["status"] == "ok"));
    // The diagnostic must not create accounts or secrets as a side effect.
    assert!(!dir.path().join("launcher_accounts.json").exists());
    assert!(!dir.path().join("launcher_secrets.key").exists());
}

#[test]
fn prune_deletes_only_unreferenced_library_files() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    let metadata = serde_json::json!({
        "id": "1.21.4", "type": "release", "mainClass": "TestMain",
        "libraries": [{"name": "g:a:1"}],
        "downloads": {"client": {"url": "http://127.0.0.1:1/unreachable"}},
        "javaVersion": {"majorVersion": 17}
    });
    std::fs::write(
        game.join("versions/1.21.4/1.21.4.json"),
        metadata.to_string(),
    )
    .unwrap();
    let keep = game.join("libraries/g/a/1/a-1.jar");
    let junk = game.join("libraries/junk/x/1/x-1.jar");
    std::fs::create_dir_all(keep.parent().unwrap()).unwrap();
    std::fs::create_dir_all(junk.parent().unwrap()).unwrap();
    std::fs::write(&keep, b"keep").unwrap();
    std::fs::write(&junk, b"junk").unwrap();
    std::fs::create_dir_all(game.join("libraries/fabric")).unwrap();
    std::fs::write(
        game.join("libraries/fabric/fabric-profile-1.21.4.json"),
        b"{}",
    )
    .unwrap();

    let plan = run(&game, &["prune", "--json"]);
    assert!(plan.status.success());
    let value: serde_json::Value = serde_json::from_slice(&plan.stdout).unwrap();
    let libraries = value["libraries"].as_array().unwrap();
    // Compare by file name: the launcher may print absolute, short (8.3) or
    // mixed-separator paths on Windows, and none of that changes the meaning.
    let listed: Vec<String> = libraries
        .iter()
        .filter_map(|value| value.as_str())
        .filter_map(|text| std::path::Path::new(text).file_name())
        .map(|name| name.to_string_lossy().to_string())
        .collect();
    assert!(
        listed.iter().any(|name| name == "x-1.jar"),
        "unreferenced library was not listed; got {libraries:?}"
    );
    assert!(
        !listed.iter().any(|name| name == "a-1.jar"),
        "referenced library was listed for deletion; got {libraries:?}"
    );
    assert!(junk.is_file(), "dry run must not delete anything");

    let applied = run(&game, &["prune", "--yes"]);
    assert!(applied.status.success());
    assert!(!junk.exists());
    assert!(keep.is_file());
    assert!(game
        .join("libraries/fabric/fabric-profile-1.21.4.json")
        .is_file());
}

#[test]
fn json_listings_and_completions_are_scriptable() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");

    let installed = run(&game, &["list-installed", "--json"]);
    assert!(installed.status.success());
    let value: serde_json::Value = serde_json::from_slice(&installed.stdout).unwrap();
    assert_eq!(value["instances"][0]["id"], "1.21.4");
    assert_eq!(value["account"], serde_json::Value::Null);

    let mods = run(&game, &["list-mods", "-v", "1.21.4", "--json"]);
    assert!(mods.status.success());
    let value: serde_json::Value = serde_json::from_slice(&mods.stdout).unwrap();
    assert_eq!(value["mods"][0]["file"], "example.jar");

    let backups = run(&game, &["list-backups", "--json"]);
    assert!(backups.status.success());
    let value: serde_json::Value = serde_json::from_slice(&backups.stdout).unwrap();
    assert_eq!(value["total"], 0);

    let completions = run(&dir.path().join("no-game"), &["completions", "fish"]);
    assert!(completions.status.success());
    assert!(String::from_utf8_lossy(&completions.stdout).contains("complete -c hot-rs-launcher"));
    assert!(!dir.path().join("no-game").exists());
}

#[test]
fn removing_a_base_version_keeps_shared_loader_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    make_instance(&game, "pack");
    std::fs::write(
        game.join("versions/pack/instance.json"),
        br#"{"base":"1.21.4","loader":"fabric"}"#,
    )
    .unwrap();
    let profile = game.join("libraries/fabric/fabric-profile-1.21.4.json");
    std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
    std::fs::write(
        &profile,
        br#"{"mainClass":"x","libraries":[],"profile_format":1}"#,
    )
    .unwrap();

    let removed = run(&game, &["remove-version", "--yes", "-v", "1.21.4"]);
    assert!(
        removed.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&removed.stderr)
    );
    assert!(profile.is_file(), "shared loader profile must survive");
    assert!(String::from_utf8_lossy(&removed.stdout).contains("still use it"));
}

#[cfg(unix)]
#[test]
fn instance_config_overrides_apply_to_dry_run_and_reset_cleanly() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    assert!(run(&game, &["offline", "ConfigTester"]).status.success());

    let java = dir.path().join("fake-java");
    std::fs::write(
        &java,
        "#!/bin/sh\nif [ \"$1\" = '-version' ]; then echo 'openjdk version \"21.0.2\"' >&2; exit 0; fi\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o700)).unwrap();

    // Write per-instance overrides via `config`.
    let set = run(
        &game,
        &[
            "config",
            "-v",
            "1.21.4",
            "--ram",
            "3G",
            "--gc",
            "zgc",
            "--fullscreen",
            "--server",
            "play.example.org:25565",
            "--notes",
            "Optimization pack",
            "--json",
        ],
    );
    assert!(
        set.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&set.stderr)
    );
    let cfg: serde_json::Value = serde_json::from_slice(&set.stdout).unwrap();
    assert_eq!(cfg["has_overrides"], true);
    assert_eq!(cfg["ram_mb"], 3072);
    assert_eq!(cfg["gc"], "zgc");
    assert_eq!(cfg["fullscreen"], true);
    assert_eq!(cfg["server"], "play.example.org:25565");
    assert_eq!(cfg["notes"], "Optimization pack");

    // `list-installed --json` surfaces per-instance override & telemetry fields.
    let listed = run(&game, &["list-installed", "--json"]);
    assert!(listed.status.success());
    let listed_json: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed_json["instances"][0]["has_overrides"], true);
    assert_eq!(listed_json["instances"][0]["launch_count"], 0);
    assert_eq!(listed_json["instances"][0]["play_time_secs"], 0);

    // `play --dry-run` inherits per-instance overrides automatically.
    let dry = run(
        &game,
        &[
            "play",
            "-v",
            "1.21.4",
            "--java",
            java.to_str().unwrap(),
            "--dry-run",
        ],
    );
    assert!(
        dry.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let out = String::from_utf8_lossy(&dry.stdout);
    assert!(out.contains("-Xmx3072M"), "missing inherited RAM: {out}");
    assert!(out.contains("-XX:+UseZGC"), "missing inherited GC: {out}");
    assert!(
        out.contains("--fullscreen"),
        "missing inherited fullscreen: {out}"
    );
    assert!(
        out.contains("play.example.org"),
        "missing inherited server: {out}"
    );

    // Explicit CLI flags override instance.json.
    let cli_override = run(
        &game,
        &[
            "play",
            "-v",
            "1.21.4",
            "--java",
            java.to_str().unwrap(),
            "--ram",
            "1G",
            "--dry-run",
        ],
    );
    assert!(cli_override.status.success());
    let out2 = String::from_utf8_lossy(&cli_override.stdout);
    assert!(
        out2.contains("-Xmx1024M"),
        "explicit CLI RAM should win: {out2}"
    );

    // `config --reset` clears overrides cleanly.
    let reset = run(&game, &["config", "-v", "1.21.4", "--reset", "--json"]);
    assert!(reset.status.success());
    let cfg_after: serde_json::Value = serde_json::from_slice(&reset.stdout).unwrap();
    assert_eq!(cfg_after["has_overrides"], false);
    assert_eq!(cfg_after["ram_mb"], serde_json::Value::Null);
}

#[test]
fn ping_command_queries_local_slp_server_and_outputs_json() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn write_varint(buf: &mut Vec<u8>, mut value: i32) {
        let mut v = value as u32;
        loop {
            let mut b = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            buf.push(b);
            if v == 0 {
                break;
            }
        }
        let _ = &mut value;
    }

    fn read_varint<R: Read>(r: &mut R) -> i32 {
        let mut num = 0;
        let mut res = 0i32;
        loop {
            let mut b = [0u8; 1];
            r.read_exact(&mut b).unwrap();
            res |= ((b[0] & 0x7f) as i32) << (7 * num);
            num += 1;
            if (b[0] & 0x80) == 0 {
                return res;
            }
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        // Handshake packet
        let len = read_varint(&mut stream) as usize;
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf).unwrap();
        // Status request packet
        let len2 = read_varint(&mut stream) as usize;
        let mut buf2 = vec![0u8; len2];
        stream.read_exact(&mut buf2).unwrap();

        // Status response JSON
        let payload = r#"{"version":{"name":"1.21.4 Paper","protocol":769},"players":{"max":100,"online":12},"description":{"text":"§aCLI Test Server"}}"#;
        let mut body = Vec::new();
        write_varint(&mut body, 0);
        write_varint(&mut body, payload.len() as i32);
        body.extend_from_slice(payload.as_bytes());
        let mut frame = Vec::new();
        write_varint(&mut frame, body.len() as i32);
        frame.extend_from_slice(&body);
        stream.write_all(&frame).unwrap();

        // Ping request -> echo pong
        let len3 = read_varint(&mut stream) as usize;
        let mut ping_pkt = vec![0u8; len3];
        stream.read_exact(&mut ping_pkt).unwrap();
        let mut pong = Vec::new();
        write_varint(&mut pong, ping_pkt.len() as i32);
        pong.extend_from_slice(&ping_pkt);
        stream.write_all(&pong).unwrap();
    });

    let dir = tempfile::tempdir().unwrap();
    let result = run(
        &dir.path().join("no-game"),
        &["ping", &format!("127.0.0.1:{port}"), "--json"],
    );
    handle.join().unwrap();
    assert!(
        result.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&result.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(value["host"], "127.0.0.1");
    assert_eq!(value["port"], port);
    assert_eq!(value["version_name"], "1.21.4 Paper");
    assert_eq!(value["protocol"], 769);
    assert_eq!(value["players_online"], 12);
    assert_eq!(value["players_max"], 100);
    assert_eq!(value["motd"], "CLI Test Server");
    assert!(!dir.path().join("no-game").exists());
}

#[test]
fn wizard_refuses_non_tty_without_creating_files() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("wizard-game");
    let result = run(&game, &["wizard"]);
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.to_ascii_lowercase().contains("interactive")
            || stderr.to_ascii_lowercase().contains("terminal"),
        "unexpected stderr: {stderr}"
    );
    assert!(!game.exists());
}

fn write_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
    use std::io::Write;
    let file = std::fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    for (name, bytes) in entries {
        zip.start_file(*name, zip::write::FileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn import_detects_and_installs_dropped_assets_and_traditional_zip_modpacks_offline() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.20.1");
    let drops = dir.path().join("my drops");
    std::fs::create_dir_all(&drops).unwrap();

    let jar = drops.join("cool mod.jar");
    write_zip(
        &jar,
        &[(
            "META-INF/mods.toml",
            b"[[mods]]\nmodId=\"coolmod\"\ndisplayName=\"Cool Mod\"\n",
        )],
    );
    let rp = drops.join("pretty.zip");
    write_zip(
        &rp,
        &[(
            "pack.mcmeta",
            br#"{"pack":{"pack_format":15,"description":"Pretty"}}"#,
        )],
    );
    // MultiMC/Prism traditional zip wrapped in a top-level folder (no network needed).
    let prism = drops.join("prism.zip");
    write_zip(
        &prism,
        &[
            (
                "Prism Pack/mmc-pack.json",
                br#"{"components":[{"uid":"net.minecraft","version":"1.20.1"},{"uid":"net.minecraftforge","version":"47.4.20"}]}"#,
            ),
            ("Prism Pack/instance.cfg", b"name=Prism Pack\nMaxMemAlloc=4096\n"),
            ("Prism Pack/.minecraft/config/a.toml", b"x=1"),
        ],
    );

    // Dry run lists every detected type as JSON without touching the game dir.
    let inspect = run(
        &game,
        &[
            "import",
            jar.to_str().unwrap(),
            rp.to_str().unwrap(),
            prism.to_str().unwrap(),
            "--dry-run",
            "--json",
        ],
    );
    assert!(
        inspect.status.success(),
        "{}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    let listed: serde_json::Value = serde_json::from_slice(&inspect.stdout).unwrap();
    let kinds: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["kind"]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["mod", "resource_pack", "modpack"]);
    assert_eq!(listed[2]["kind"]["format"], "multi_mc");
    assert_eq!(listed[2]["kind"]["loader"], "forge");

    // A pasted terminal drop string (quoted + percent-encoded file:// URI) imports everything.
    let uri_rp = rp.display().to_string().replace(' ', "%20");
    let pasted = format!("'{}' file://{}", jar.display(), uri_rp);
    let result = run(
        &game,
        &["import", &pasted, "-v", "1.20.1", "--enable", "--json"],
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["imported"].as_array().unwrap().len(), 2);
    let inst = game.join("versions/1.20.1");
    assert!(inst.join("mods/cool mod.jar").is_file());
    assert!(inst.join("resourcepacks/pretty.zip").is_file());
    let options = std::fs::read_to_string(inst.join("options.txt")).unwrap();
    assert!(options.contains("file/pretty.zip"), "{options}");

    // Traditional .zip modpack through import-modpack.
    let pack = run(
        &game,
        &[
            "import-modpack",
            prism.to_str().unwrap(),
            "--name",
            "prism-inst",
            "--json",
        ],
    );
    assert!(
        pack.status.success(),
        "{}",
        String::from_utf8_lossy(&pack.stderr)
    );
    let pack: serde_json::Value = serde_json::from_slice(&pack.stdout).unwrap();
    assert_eq!(pack["format"], "multimc");
    assert_eq!(pack["loader"], "forge");
    assert_eq!(pack["loader_version"], "47.4.20");
    assert!(game.join("versions/prism-inst/config/a.toml").is_file());
    assert!(game.join("versions/prism-inst/prism-inst.json").is_file());

    // Unknown files fail clearly with a non-zero exit code.
    let junk = drops.join("notes.txt");
    std::fs::write(&junk, "hello").unwrap();
    let bad = run(&game, &["import", junk.to_str().unwrap(), "-v", "1.20.1"]);
    assert!(!bad.status.success());
}

#[test]
fn servers_bookmarks_nbt_and_concurrent_ping_work_offline() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn write_varint(buf: &mut Vec<u8>, value: i32) {
        let mut v = value as u32;
        loop {
            let mut b = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            buf.push(b);
            if v == 0 {
                break;
            }
        }
    }

    fn read_varint<R: Read>(r: &mut R) -> i32 {
        let mut num = 0;
        let mut res = 0i32;
        loop {
            let mut b = [0u8; 1];
            r.read_exact(&mut b).unwrap();
            res |= ((b[0] & 0x7f) as i32) << (7 * num);
            num += 1;
            if (b[0] & 0x80) == 0 {
                return res;
            }
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let len = read_varint(&mut stream) as usize;
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf).unwrap();
        let len2 = read_varint(&mut stream) as usize;
        let mut buf2 = vec![0u8; len2];
        stream.read_exact(&mut buf2).unwrap();

        let payload = br#"{"version":{"name":"1.21.4","protocol":769},"players":{"max":50,"online":7},"description":{"text":"CLI Bookmark Server"}}"#;
        let mut body = Vec::new();
        write_varint(&mut body, 0x00);
        write_varint(&mut body, payload.len() as i32);
        body.extend_from_slice(payload);
        let mut packet = Vec::new();
        write_varint(&mut packet, body.len() as i32);
        packet.extend_from_slice(&body);
        stream.write_all(&packet).unwrap();
        stream.flush().unwrap();

        // Optional ping packet
        let mut ping_buf = [0u8; 32];
        if let Ok(n) = stream.read(&mut ping_buf) {
            if n > 0 {
                let _ = stream.write_all(&ping_buf[..n]);
                let _ = stream.flush();
            }
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    let addr = format!("127.0.0.1:{port}");

    let added = run(
        &game,
        &["add-server", &addr, "--name", "Local Test", "--json"],
    );
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added_json: serde_json::Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(added_json["name"], "Local Test");
    assert_eq!(added_json["address"], addr);

    // Reject invalid address.
    let bad = run(&game, &["add-server", "not a valid host:99999"]);
    assert!(!bad.status.success());

    // Concurrent SLP ping via `servers --ping --json`.
    let pinged = run(&game, &["servers", "-v", "1.21.4", "--ping", "--json"]);
    assert!(
        pinged.status.success(),
        "{}",
        String::from_utf8_lossy(&pinged.stderr)
    );
    let pinged_json: serde_json::Value = serde_json::from_slice(&pinged.stdout).unwrap();
    assert_eq!(pinged_json["online"], 1);
    assert_eq!(pinged_json["servers"][0]["status"]["players_online"], 7);
    assert_eq!(
        pinged_json["servers"][0]["status"]["motd"],
        "CLI Bookmark Server"
    );
    handle.join().unwrap();

    // Remove bookmark and confirm empty.
    let removed = run(&game, &["remove-server", &addr, "--json"]);
    assert!(removed.status.success());
    let listed = run(&game, &["servers", "--json"]);
    let listed_json: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed_json["total"], 0);
}

#[test]
fn logs_options_stats_and_mod_detail_batch_toggle_work_offline() {
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    let vdir = game.join("versions/1.21.4");

    // 1. Logs: latest.log + --errors + --filter + --crash
    std::fs::create_dir_all(vdir.join("logs")).unwrap();
    std::fs::write(
        vdir.join("logs/latest.log"),
        "[10:00:01] [main/INFO]: Starting game\n\
         [10:00:02] [main/WARN]: Deprecated mixin\n\
         [10:00:03] [main/ERROR]: OutOfMemoryError in chunk gen\n",
    )
    .unwrap();
    let logs = run(
        &game,
        &[
            "logs",
            "-v",
            "1.21.4",
            "--errors",
            "--filter",
            "OutOfMemory",
            "--json",
        ],
    );
    assert!(
        logs.status.success(),
        "{}",
        String::from_utf8_lossy(&logs.stderr)
    );
    let logs_json: serde_json::Value = serde_json::from_slice(&logs.stdout).unwrap();
    assert_eq!(logs_json["lines"].as_array().unwrap().len(), 1);
    assert_eq!(logs_json["error_count"], 1);
    assert_eq!(logs_json["warn_count"], 1);

    // 2. Options: preset + key=val override preserving custom keys
    std::fs::write(vdir.join("options.txt"), "customKey:keepMe\nfov:0.5\n").unwrap();
    let opts = run(
        &game,
        &[
            "options",
            "-v",
            "1.21.4",
            "--preset",
            "performance",
            "lang=zh_cn",
            "--json",
        ],
    );
    assert!(
        opts.status.success(),
        "{}",
        String::from_utf8_lossy(&opts.stderr)
    );
    let opts_json: serde_json::Value = serde_json::from_slice(&opts.stdout).unwrap();
    assert_eq!(opts_json["options"]["renderDistance"], "8");
    assert_eq!(opts_json["options"]["lang"], "zh_cn");
    assert_eq!(opts_json["options"]["customKey"], "keepMe");

    // 3. Mod metadata inspection (--detail) and batch disable/enable (--all)
    write_zip(
        &vdir.join("mods/sodium-0.6.jar"),
        &[(
            "fabric.mod.json",
            br#"{"id":"sodium","name":"Sodium","version":"0.6.0","authors":["jellysquid3"]}"#,
        )],
    );
    let detail = run(&game, &["list-mods", "-v", "1.21.4", "--detail", "--json"]);
    assert!(
        detail.status.success(),
        "{}",
        String::from_utf8_lossy(&detail.stderr)
    );
    let detail_json: serde_json::Value = serde_json::from_slice(&detail.stdout).unwrap();
    let sodium = detail_json["mods"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["file"] == "sodium-0.6.jar")
        .unwrap();
    assert_eq!(sodium["meta"]["id"], "sodium");
    assert_eq!(sodium["meta"]["version"], "0.6.0");

    let dis_all = run(&game, &["disable-mod", "-v", "1.21.4", "--all"]);
    assert!(dis_all.status.success());
    assert!(vdir.join("mods/sodium-0.6.jar.disabled").is_file());
    assert!(vdir.join("mods/example.jar.disabled").is_file());

    let en_all = run(&game, &["enable-mod", "-v", "1.21.4", "--all"]);
    assert!(en_all.status.success());
    assert!(vdir.join("mods/sodium-0.6.jar").is_file());
    assert!(vdir.join("mods/example.jar").is_file());

    // 4. Disk usage & playtime stats
    let stats = run(&game, &["stats", "--json"]);
    assert!(
        stats.status.success(),
        "{}",
        String::from_utf8_lossy(&stats.stderr)
    );
    let stats_json: serde_json::Value = serde_json::from_slice(&stats.stdout).unwrap();
    assert!(stats_json["total_bytes"].as_u64().unwrap() > 0);
    assert_eq!(stats_json["instances"][0]["id"], "1.21.4");
    assert_eq!(stats_json["total_mods"], 2);
}

#[cfg(unix)]
#[test]
fn play_without_version_flag_still_inherits_instance_config_overrides() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    assert!(run(&game, &["offline", "AutoVer"]).status.success());
    let java = dir.path().join("fake-java");
    std::fs::write(
        &java,
        "#!/bin/sh\nif [ \"$1\" = '-version' ]; then echo 'openjdk version \"21.0.2\"' >&2; exit 0; fi\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&java, std::fs::Permissions::from_mode(0o700)).unwrap();

    assert!(run(
        &game,
        &[
            "config",
            "-v",
            "1.21.4",
            "--ram",
            "5G",
            "--fullscreen",
            "--server",
            "auto.example.net:25565",
        ],
    )
    .status
    .success());

    // Omit `-v`: play must resolve the sole installed version AND inherit instance.json!
    let dry = run(
        &game,
        &["play", "--java", java.to_str().unwrap(), "--dry-run"],
    );
    assert!(
        dry.status.success(),
        "{}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let out = String::from_utf8_lossy(&dry.stdout);
    assert!(
        out.contains("-Xmx5120M"),
        "expected inherited 5G RAM: {out}"
    );
    assert!(
        out.contains("--fullscreen"),
        "expected inherited fullscreen: {out}"
    );
    assert!(
        out.contains("auto.example.net"),
        "expected inherited server: {out}"
    );
}

#[test]
fn resource_detail_smart_recommend_and_exact_version_install_via_mock_modrinth() {
    use sha1::{Digest, Sha1};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    // Build real in-memory ZIP archives for resource pack, shader pack, and data pack.
    fn make_zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            for (name, data) in files {
                zip.start_file(*name, zip::write::FileOptions::default())
                    .unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }
    fn sha1_hex(bytes: &[u8]) -> String {
        let mut h = Sha1::new();
        h.update(bytes);
        hex::encode(h.finalize())
    }

    let rp_zip = make_zip_bytes(&[(
        "pack.mcmeta",
        br#"{"pack":{"pack_format":46,"description":"Stay True"}}"#,
    )]);
    let rp_sha1 = sha1_hex(&rp_zip);
    let shader_zip = make_zip_bytes(&[("shaders/gbuffers_basic.vsh", b"// shader")]);
    let shader_sha1 = sha1_hex(&shader_zip);
    let dp_zip = make_zip_bytes(&[(
        "pack.mcmeta",
        br#"{"pack":{"pack_format":61,"description":"Terralith"}}"#,
    )]);
    let dp_sha1 = sha1_hex(&dp_zip);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let base_url = format!("http://127.0.0.1:{port}");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);

    let rp_zip_c = rp_zip.clone();
    let shader_zip_c = shader_zip.clone();
    let dp_zip_c = dp_zip.clone();
    let base_srv = base_url.clone();

    let server = std::thread::spawn(move || {
        for stream in listener.incoming() {
            if stop_srv.load(Ordering::Relaxed) {
                break;
            }
            let Ok(mut stream) = stream else { break };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let mut req_buf = Vec::new();
            let mut chunk = [0u8; 2048];
            while let Ok(n) = stream.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&chunk[..n]);
                if req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let req_text = String::from_utf8_lossy(&req_buf);
            let first_line = req_text.lines().next().unwrap_or("");
            let mut parts = first_line.split_whitespace();
            let method = parts.next().unwrap_or("GET");
            let full_path = parts.next().unwrap_or("/");
            let path = full_path.split('?').next().unwrap_or(full_path);

            let (status, content_type, body): (&str, &str, Vec<u8>) = match path {
                "/v2/project/sodium" | "/v2/project/proj-sodium" => (
                    "200 OK",
                    "application/json",
                    serde_json::json!({
                        "id": "proj-sodium",
                        "slug": "sodium",
                        "project_type": "mod",
                        "title": "Sodium",
                        "description": "Fast rendering engine",
                        "downloads": 15000000,
                        "followers": 90000,
                        "categories": ["optimization"],
                        "license": { "id": "LGPL-3.0" },
                        "client_side": "required",
                        "server_side": "unsupported"
                    })
                    .to_string()
                    .into_bytes(),
                ),
                "/v2/project/proj-sodium/version" | "/v2/project/sodium/version" => (
                    "200 OK",
                    "application/json",
                    serde_json::json!([
                        {
                            "id": "ver-sodium-beta",
                            "name": "Sodium 0.6.1-beta.1",
                            "version_number": "0.6.1-beta.1+mc1.21.4",
                            "version_type": "beta",
                            "date_published": "2025-03-01T10:00:00Z",
                            "downloads": 5000,
                            "game_versions": ["1.21.4"],
                            "loaders": ["fabric"],
                            "dependencies": [{ "project_id": "proj-fapi", "dependency_type": "required" }],
                            "files": [{
                                "url": format!("{base_srv}/dl/sodium-beta.jar"),
                                "filename": "sodium-beta.jar",
                                "primary": true,
                                "size": 1000,
                                "hashes": { "sha1": "0000000000000000000000000000000000000000" }
                            }]
                        },
                        {
                            "id": "ver-sodium-rec",
                            "name": "Sodium 0.6.0",
                            "version_number": "0.6.0+mc1.21.4",
                            "version_type": "release",
                            "date_published": "2025-02-20T10:00:00Z",
                            "downloads": 200000,
                            "game_versions": ["1.21.4"],
                            "loaders": ["fabric"],
                            "dependencies": [{ "project_id": "proj-fapi", "dependency_type": "required" }],
                            "changelog": "Improved chunk meshing",
                            "files": [{
                                "url": format!("{base_srv}/dl/sodium-0.6.0.jar"),
                                "filename": "sodium-0.6.0.jar",
                                "primary": true,
                                "size": 2000,
                                "hashes": { "sha1": "0000000000000000000000000000000000000000" }
                            }]
                        }
                    ])
                    .to_string()
                    .into_bytes(),
                ),
                "/v2/projects" => (
                    "200 OK",
                    "application/json",
                    serde_json::json!([
                        {
                            "id": "proj-fapi",
                            "slug": "fabric-api",
                            "title": "Fabric API"
                        }
                    ])
                    .to_string()
                    .into_bytes(),
                ),
                "/v2/project/stay-true" | "/v2/project/proj-rp" => (
                    "200 OK",
                    "application/json",
                    serde_json::json!({
                        "id": "proj-rp",
                        "slug": "stay-true",
                        "project_type": "resourcepack",
                        "title": "Stay True",
                        "description": "Enhanced vanilla textures",
                        "downloads": 500000,
                        "followers": 10000,
                        "license": { "id": "ARR" }
                    })
                    .to_string()
                    .into_bytes(),
                ),
                "/v2/project/proj-rp/version" | "/v2/project/stay-true/version" => (
                    "200 OK",
                    "application/json",
                    serde_json::json!([
                        {
                            "id": "ver-rp-rec",
                            "name": "Stay True 1.21.4",
                            "version_number": "1.21.4-v1",
                            "version_type": "release",
                            "date_published": "2025-02-15T00:00:00Z",
                            "downloads": 80000,
                            "game_versions": ["1.21.4"],
                            "loaders": ["minecraft"],
                            "dependencies": [],
                            "files": [{
                                "url": format!("{base_srv}/dl/stay-true.zip"),
                                "filename": "stay-true-1.21.4.zip",
                                "primary": true,
                                "size": rp_zip_c.len(),
                                "hashes": { "sha1": rp_sha1 }
                            }]
                        }
                    ])
                    .to_string()
                    .into_bytes(),
                ),
                "/v2/version/ver-rp-rec" => (
                    "200 OK",
                    "application/json",
                    serde_json::json!({
                        "id": "ver-rp-rec",
                        "name": "Stay True 1.21.4",
                        "version_number": "1.21.4-v1",
                        "version_type": "release",
                        "game_versions": ["1.21.4"],
                        "loaders": ["minecraft"],
                        "files": [{
                            "url": format!("{base_srv}/dl/stay-true.zip"),
                            "filename": "stay-true-1.21.4.zip",
                            "primary": true,
                            "size": rp_zip_c.len(),
                            "hashes": { "sha1": rp_sha1 }
                        }]
                    })
                    .to_string()
                    .into_bytes(),
                ),
                "/v2/project/bsl" | "/v2/project/proj-bsl" => (
                    "200 OK",
                    "application/json",
                    serde_json::json!({
                        "id": "proj-bsl",
                        "slug": "bsl",
                        "project_type": "shader",
                        "title": "BSL Shaders",
                        "description": "Warm customizable shaders",
                        "downloads": 800000,
                        "followers": 20000,
                        "license": { "id": "MIT" }
                    })
                    .to_string()
                    .into_bytes(),
                ),
                "/v2/version/ver-bsl-iris" => (
                    "200 OK",
                    "application/json",
                    serde_json::json!({
                        "id": "ver-bsl-iris",
                        "name": "BSL v8.4 Iris",
                        "version_number": "8.4.0",
                        "version_type": "release",
                        "game_versions": ["1.21.4"],
                        "loaders": ["iris", "optifine"],
                        "files": [{
                            "url": format!("{base_srv}/dl/bsl-8.4.zip"),
                            "filename": "BSL_v8.4.zip",
                            "primary": true,
                            "size": shader_zip_c.len(),
                            "hashes": { "sha1": shader_sha1 }
                        }]
                    })
                    .to_string()
                    .into_bytes(),
                ),
                "/v2/project/terralith" | "/v2/project/proj-dp" => (
                    "200 OK",
                    "application/json",
                    serde_json::json!({
                        "id": "proj-dp",
                        "slug": "terralith",
                        "project_type": "datapack",
                        "title": "Terralith",
                        "description": "Overworld biome overhaul",
                        "downloads": 300000,
                        "followers": 12000,
                        "license": { "id": "MIT" }
                    })
                    .to_string()
                    .into_bytes(),
                ),
                "/v2/version/ver-dp-1" => (
                    "200 OK",
                    "application/json",
                    serde_json::json!({
                        "id": "ver-dp-1",
                        "name": "Terralith 2.5.8",
                        "version_number": "2.5.8",
                        "version_type": "release",
                        "game_versions": ["1.21.4"],
                        "loaders": ["datapack"],
                        "files": [{
                            "url": format!("{base_srv}/dl/terralith.zip"),
                            "filename": "Terralith_2.5.8.zip",
                            "primary": true,
                            "size": dp_zip_c.len(),
                            "hashes": { "sha1": dp_sha1 }
                        }]
                    })
                    .to_string()
                    .into_bytes(),
                ),
                "/dl/stay-true.zip" => ("200 OK", "application/zip", rp_zip_c.clone()),
                "/dl/bsl-8.4.zip" => ("200 OK", "application/zip", shader_zip_c.clone()),
                "/dl/terralith.zip" => ("200 OK", "application/zip", dp_zip_c.clone()),
                _ => ("404 Not Found", "text/plain", b"not found".to_vec()),
            };

            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccept-Ranges: none\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            if method != "HEAD" {
                let _ = stream.write_all(&body);
            }
            let _ = stream.flush();
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let game = dir.path().join("game");
    make_instance(&game, "1.21.4");
    // Drop a fabric-api jar so dependency status reports installed = true!
    write_zip(
        &game.join("versions/1.21.4/mods/fabric-api-0.115.0.jar"),
        &[(
            "fabric.mod.json",
            br#"{"id":"fabric-api","name":"Fabric API","version":"0.115.0"}"#,
        )],
    );

    let api_env = format!("{base_url}/v2");
    let run_mock = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_hot-rs-launcher"))
            .args(args)
            .arg("--dir")
            .arg(&game)
            .env("NO_COLOR", "1")
            .env("MC_LAUNCHER_MODRINTH_API", &api_env)
            .output()
            .unwrap()
    };

    // 1. `detail sodium --json`: smart recommendation picks stable `ver-sodium-rec` + resolves Fabric API as installed.
    let detail_json_out = run_mock(&[
        "detail", "sodium", "-v", "1.21.4", "--loader", "fabric", "--json",
    ]);
    assert!(
        detail_json_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&detail_json_out.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&detail_json_out.stdout).unwrap();
    assert_eq!(parsed["recommended"]["id"], "ver-sodium-rec");
    assert_eq!(parsed["project"]["slug"], "sodium");
    let rec_ver = parsed["versions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "ver-sodium-rec")
        .unwrap();
    assert_eq!(rec_ver["recommended"], true);
    assert_eq!(rec_ver["dependencies"][0]["title"], "Fabric API");
    assert_eq!(rec_ver["dependencies"][0]["installed"], true);

    // 2. Human-readable `detail sodium` renders smart recommendation, loaders, MC versions & deps.
    let detail_text_out = run_mock(&["detail", "sodium", "-v", "1.21.4", "--loader", "fabric"]);
    assert!(
        detail_text_out.status.success(),
        "{}",
        String::from_utf8_lossy(&detail_text_out.stderr)
    );
    let detail_text = String::from_utf8_lossy(&detail_text_out.stdout);
    assert!(
        detail_text.contains("Smart Recommendation"),
        "{detail_text}"
    );
    assert!(detail_text.contains("0.6.0+mc1.21.4"), "{detail_text}");
    assert!(detail_text.contains("Fabric API"), "{detail_text}");

    // 3. `detail stay-true --install --enable --yes`: installs smart-recommended resource pack + enables in options.txt.
    let rp_out = run_mock(&[
        "detail",
        "stay-true",
        "-v",
        "1.21.4",
        "--install",
        "--enable",
        "--yes",
    ]);
    assert!(
        rp_out.status.success(),
        "{}",
        String::from_utf8_lossy(&rp_out.stderr)
    );
    assert!(game
        .join("versions/1.21.4/resourcepacks/stay-true-1.21.4.zip")
        .is_file());
    let opts = std::fs::read_to_string(game.join("versions/1.21.4/options.txt")).unwrap();
    assert!(opts.contains("stay-true-1.21.4.zip"), "{opts}");

    // 4. `download-shader bsl --mod-version ver-bsl-iris --enable`: installs exact shader version ID.
    let sh_out = run_mock(&[
        "download-shader",
        "bsl",
        "-v",
        "1.21.4",
        "--mod-version",
        "ver-bsl-iris",
        "--enable",
    ]);
    assert!(
        sh_out.status.success(),
        "{}",
        String::from_utf8_lossy(&sh_out.stderr)
    );
    assert!(game
        .join("versions/1.21.4/shaderpacks/BSL_v8.4.zip")
        .is_file());

    // 5. `download-datapack terralith --mod-version ver-dp-1`: installs exact data pack version ID.
    let dp_out = run_mock(&[
        "download-datapack",
        "terralith",
        "-v",
        "1.21.4",
        "--mod-version",
        "ver-dp-1",
    ]);
    assert!(
        dp_out.status.success(),
        "{}",
        String::from_utf8_lossy(&dp_out.stderr)
    );
    assert!(game
        .join("versions/1.21.4/datapacks/Terralith_2.5.8.zip")
        .is_file());

    // Shut down mock HTTP listener cleanly.
    stop.store(true, Ordering::Relaxed);
    let _ = std::net::TcpStream::connect(("127.0.0.1", port));
    server.join().unwrap();
}

#[test]
fn login_preflight_is_local_redacted_and_scriptable() {
    for id in [
        "bad-secret-identifier",
        "780b5c81-2d65-40a0-8f95-65d1671a980a",
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_hot-rs-launcher"))
            .args(["login", "--check", "--manual-callback", "--json"])
            .env("MC_LAUNCHER_CLIENT_ID", id)
            .output()
            .unwrap();
        assert_eq!(result.status.success(), id.len() == 36);
        let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["network"], false);
        assert_eq!(report["registration_verified"], false);
        assert!(!report.to_string().contains(id));
    }
}

#[test]
fn instance_removal_aliases_require_explicit_confirmation_and_dry_run_wins() {
    let dir = tempfile::tempdir().unwrap();
    make_instance(dir.path(), "keep");
    for alias in ["remove-version", "delete-version"] {
        assert!(!run(dir.path(), &[alias, "keep"]).status.success());
        let preview = run(dir.path(), &[alias, "keep", "--yes", "--dry-run", "--json"]);
        assert!(preview.status.success());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&preview.stdout).unwrap()["dry_run"],
            true
        );
        assert!(dir.path().join("versions/keep/keep.jar").exists());
        assert!(
            !run(dir.path(), &[alias, "keep", "--yes", "-v", "different"])
                .status
                .success()
        );
    }
    let done = run(dir.path(), &["delete-version", "keep", "--yes", "--json"]);
    assert!(done.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&done.stdout).unwrap()["dry_run"],
        false
    );
    assert!(!dir.path().join("versions/keep").exists());
}

#[test]
fn public_client_settings_are_local_redacted_and_never_replace_an_account() {
    use std::fs;
    const APP: &str = "10000000-0203-4531-9012-300000000012";
    const OTHER: &str = "20000000-0203-4531-9012-300000000012";
    const ENV: &str = "MC_LAUNCHER_CLIENT_ID";
    let temp = tempfile::tempdir().unwrap();
    let game = temp.path().join("游戏");
    let file = game.join("launcher_microsoft_client_id.txt");
    let exec = |args: &[&str], env: Option<&str>, ok: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hot-rs-launcher"));
        cmd.env_remove(ENV);
        if let Some(value) = env {
            cmd.env(ENV, value);
        }
        let out = cmd
            .args(args)
            .args(["--json", "--dir"])
            .arg(&game)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), ok, "{out:?}");
        for raw in [APP, OTHER, "private-mistake"] {
            assert!(!String::from_utf8_lossy(&out.stdout).contains(raw));
            assert!(!String::from_utf8_lossy(&out.stderr).contains(raw));
        }
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["network"], false);
        assert_eq!(value["registration_verified"], false);
        value
    };
    let original = exec(&["microsoft-client"], None, true);
    assert_eq!(original["saved_client"], false);
    assert!(!game.exists());
    let bad = exec(&["microsoft-client", "private-mistake"], None, false);
    assert_eq!(bad["ok"], false);
    assert!(!file.exists());
    assert!(run(&game, &["offline", "Pixel"]).status.success());
    let account = game.join("launcher_accounts.json");
    let before = fs::read(&account).unwrap();
    let saved = exec(&["microsoft-client", APP], None, true);
    assert_eq!(saved["client_id_source"], "saved");
    assert_eq!(fs::read_to_string(&file).unwrap(), APP);
    for mode in [
        &["login", "--check"][..],
        &["login", "--manual-callback", "--check"],
    ] {
        let status = exec(mode, None, true);
        assert_eq!(status["client_id_source"], "saved");
        for raw in ["", "private-mistake", OTHER] {
            let status = exec(mode, Some(raw), raw == OTHER);
            assert_eq!(status["client_id_source"], "environment");
            assert_eq!(status["saved_client"], true);
        }
    }
    exec(&["microsoft-client", OTHER], None, false);
    exec(&["microsoft-client", OTHER, "--yes"], Some(APP), false);
    assert_eq!(fs::read_to_string(&file).unwrap(), APP);
    exec(&["microsoft-client", OTHER, "--yes"], None, true);
    assert_eq!(fs::read_to_string(&file).unwrap(), OTHER);
    for args in [
        vec!["microsoft-client", "--reset", APP],
        vec!["microsoft-client", "--dry-run", APP],
        vec!["microsoft-client", APP, "extra"],
    ] {
        assert!(!run(&game, &args).status.success());
        assert_eq!(fs::read_to_string(&file).unwrap(), OTHER);
    }
    exec(&["microsoft-client", "--reset"], None, true);
    assert!(!file.exists());
    assert_eq!(exec(&["microsoft-client"], None, true), original);
    assert_eq!(fs::read(account).unwrap(), before);
}

#[test]
fn invalid_environment_blocks_login_before_creating_files_or_opening_a_browser() {
    let root = tempfile::tempdir().unwrap();
    let game = root.path().join("nonexistent");
    for args in [vec!["login"], vec!["login", "--manual-callback"]] {
        let out = Command::new(env!("CARGO_BIN_EXE_hot-rs-launcher"))
            .args(args)
            .args(["--lang", "zh", "--dir"])
            .arg(&game)
            .env("MC_LAUNCHER_CLIENT_ID", "invalid-input-must-remain-hidden")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(!out.status.success());
        assert!(text.contains("环境变量无效") && text.contains("https://entra.microsoft.com/"));
        assert!(
            text.contains("set -e MC_LAUNCHER_CLIENT_ID")
                && !text.contains("invalid-input-must-remain-hidden")
        );
        assert!(!text.contains("A browser window will open") && !text.contains("/authorize?"));
        assert!(!game.exists());
    }
}

#[test]
fn browser_callbacks_have_distinct_registration_targets() {
    for (flags, uri) in [
        (vec![], "http://localhost"),
        (
            vec!["--manual-callback"],
            "https://login.microsoftonline.com/common/oauth2/nativeclient",
        ),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_hot-rs-launcher"))
            .args(["login", "--check", "--json"])
            .args(flags)
            .env(
                "MC_LAUNCHER_CLIENT_ID",
                "780b5c81-2d65-40a0-8f95-65d1671a980a",
            )
            .output()
            .unwrap();
        assert!(result.status.success());
        let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["mode"], "browser");
        assert_eq!(report["redirect_uri"], uri);
        assert_eq!(report["network"], false);
    }
}

#[test]
fn shell_completion_is_local_contextual_and_read_only() {
    use std::fs;
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("有 空格");
    let complete = |current: &str, before: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_hot-rs-launcher"))
            .arg("__complete")
            .arg(format!(":{current}"))
            .arg("--dir")
            .arg(&root)
            .args(before)
            .env("MC_LAUNCHER_CLIENT_ID", "must-not-be-printed")
            .output()
            .unwrap();
        assert!(
            result.status.success() && result.stderr.is_empty(),
            "{result:?}"
        );
        String::from_utf8(result.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(complete("-lne", &["play"]), ["-lneoforge"]);
    assert_eq!(complete("compl", &[]), ["completions"]);
    assert_eq!(complete("pw", &["completions"]), ["pwsh"]);
    assert_eq!(complete("--loader=ne", &["play"]), ["--loader=neoforge"]);
    assert_eq!(complete("f", &["play", "-l"]), ["fabric", "forge"]);
    assert_eq!(complete("zh", &["tui", "--lang"]), ["zh"]);
    let flags = complete("--", &["play", "--quilt", "--bmcl"]);
    for absent in [
        "--quilt",
        "--forge",
        "--fabric",
        "--loader",
        "--official",
        "--bmcl",
    ] {
        assert!(!flags.iter().any(|f| f == absent));
    }
    assert!(complete("", &["play", "-v"]).is_empty());
    assert!(!root.exists());
    let version = root.join("versions/测试 1");
    fs::create_dir_all(version.join("mods")).unwrap();
    fs::write(version.join("测试 1.json"), "{}").unwrap();
    fs::write(version.join("mods/one.jar"), "").unwrap();
    fs::write(version.join("mods/two.jar.disabled"), "").unwrap();
    fs::create_dir_all(version.join("saves/New World")).unwrap();
    fs::write(version.join("saves/New World/level.dat"), "").unwrap();
    fs::write(
        root.join("launcher_servers.json"),
        r#"{"servers":[{"name":"Test","address":"example.com:25565"}]}"#,
    )
    .unwrap();
    fs::write(
        root.join("version_manifest_v2.json"),
        r#"{"versions":[{"id":"测试 1"},{"id":"1.20.4"},{"id":"../bad"}]}"#,
    )
    .unwrap();
    assert_eq!(complete("", &["play", "-v"]), ["测试 1"]);
    assert_eq!(
        complete("", &["download", "--version"]),
        ["测试 1", "1.20.4", "latest", "latest-snapshot"]
    );
    assert_eq!(complete("one", &["disable-mod", "-v测试 1"]), ["one.jar"]);
    assert_eq!(complete("测", &["copy-version"]), ["测试 1"]);
    assert_eq!(
        complete("", &["disable-mod", "--version=测试 1"]),
        ["one.jar"]
    );
    assert_eq!(
        complete("", &["enable-mod", "-v", "测试 1"]),
        ["two.jar.disabled"]
    );
    assert_eq!(complete("New", &["backup-save"]), ["New World"]);
    assert_eq!(complete("ex", &["play", "--server"]), ["example.com:25565"]);
    assert!(complete("one", &["disable-mod", "-v", ".."]).is_empty());
    assert!(complete("", &["cf-search", "--cf-api-key"]).is_empty());
    assert!(!root.join("launcher_accounts.json").exists());
}

#[test]
fn completion_scripts_export_without_clobbering_existing_files() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("nonexistent");
    for shell in ["bash", "fish", "zsh", "powershell", "pwsh", "elvish"] {
        let script = run(&root, &["completions", shell]);
        assert!(
            script.status.success()
                && String::from_utf8_lossy(&script.stdout).contains("__complete")
        );
        let path = home.path().join("scripts").join(shell);
        let args = ["completions", shell, "--output", path.to_str().unwrap()];
        assert!(run(&root, &args).status.success());
        assert_eq!(std::fs::read(&path).unwrap(), script.stdout);
        std::fs::write(&path, "existing").unwrap();
        assert!(!run(&root, &args).status.success());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "existing");
    }
    assert!(!root.exists());
}

#[test]
fn selection_scopes_settings_mods_content_and_completion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for id in ["1.20.1", "1.21.4"] {
        make_instance(root, id);
    }
    let settings = root.join("launcher_tui.json");
    std::fs::write(
        &settings,
        r#"{"active_version":"1.21.4","active_loader":"fabric","future":42}"#,
    )
    .unwrap();
    let invoke = |args: &[&str]| {
        let r = run(root, args);
        assert!(r.status.success(), "{args:?}: {r:?}");
        r.stdout
    };
    let json = |args: &[&str]| serde_json::from_slice::<serde_json::Value>(&invoke(args)).unwrap();
    assert_eq!(
        json(&["select", "1.20.1", "--json"])["active_version"],
        "1.20.1"
    );
    let data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
    assert_eq!(data["future"], 42);
    assert!(data["active_loader"].is_null());
    assert_eq!(
        json(&["list-installed", "--json"])["active_version"],
        "1.20.1"
    );
    assert_eq!(json(&["config", "--ram", "3G", "--json"])["ram_mb"], 3072);
    assert_eq!(
        json(&["config", "1.21.4", "--json"])["has_overrides"],
        false
    );
    assert_eq!(
        json(&["list-mods", "-v", "1.21.4", "--json"])["instance"],
        "1.21.4"
    );
    assert_eq!(json(&["list-mods", "--json"])["instance"], "1.20.1");
    invoke(&["disable-mod", "--all"]);
    invoke(&["options", "renderDistance=9"]);
    let a = root.join("versions/1.20.1");
    let b = root.join("versions/1.21.4");
    assert!(a.join("mods/example.jar.disabled").exists());
    assert!(b.join("mods/example.jar").exists());
    assert!(std::fs::read_to_string(a.join("options.txt"))
        .unwrap()
        .contains("renderDistance:9"));
    assert!(!b.join("options.txt").exists());
    assert_eq!(
        invoke(&["__complete", ":ex", "enable-mod"]),
        b"example.jar.disabled\n"
    );
    assert_eq!(invoke(&["__complete", ":1.20", "select"]), b"1.20.1\n");
    invoke(&["select", "-v", "1.21.4", "--dry-run"]);
    for args in [
        &["select", "missing"][..],
        &["select", "../escape"],
        &["select", "--reset", "1.21.4"],
        &["remove-version", "--yes"],
    ] {
        assert!(!run(root, args).status.success());
    }
    assert_eq!(json(&["select", "--json"])["active_version"], "1.20.1");
    invoke(&["rename-version", "--name", "old-pack"]);
    assert_eq!(json(&["select", "--json"])["active_version"], "old-pack");
    std::fs::remove_dir_all(root.join("versions/old-pack")).unwrap();
    assert!(!run(root, &["disable-mod", "--all"]).status.success());
    assert!(b.join("mods/example.jar").exists());
    assert!(json(&["select", "--reset", "--json"])["active_version"].is_null());
    assert_eq!(json(&["list-mods", "--json"])["instance"], "1.21.4");
    std::fs::write(&settings, b"broken").unwrap();
    assert!(!run(root, &["select", "1.21.4"]).status.success());
    assert_eq!(std::fs::read(&settings).unwrap(), b"broken");
}
