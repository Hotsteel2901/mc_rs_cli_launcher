#!/usr/bin/env python3
"""Check internal links, bilingual example parity, CLI syntax and safe offline workflows."""

import argparse, json, re, shlex, subprocess, tempfile
from pathlib import Path
from urllib.parse import urlsplit, unquote
from qa_pty import environment, make_version

ROOT = Path(__file__).resolve().parents[1]


def main(binary):
    exe = str(Path(binary).resolve())
    pages = [
        ROOT / "README.md",
        ROOT / "README.en.md",
        *sorted((ROOT / "docs").glob("*.md")),
    ]
    blocks = {}
    internal = set()
    external = set()
    examples = set()
    for p in pages:
        body = p.read_text()
        assert body.count(chr(96) * 3) % 2 == 0, p
        for ref in re.findall(
            r"\[[^]\n]*\]\(([^)\s]+)\)|<img[^>]*src=\"([^\"]+)\"", body
        ):
            value = ref[0] or ref[1]
            parsed = urlsplit(value)
            if parsed.scheme:
                assert parsed.scheme in ("https", "http") and parsed.hostname, (
                    p,
                    value,
                )
                external.add(value)
            elif parsed.path:
                dest = (p.parent / unquote(parsed.path)).resolve()
                assert dest.is_relative_to(ROOT) and dest.exists(), (p, value)
                internal.add(dest)
        entries = []
        for line in body.splitlines():
            if re.match(r"^(?:\./target/release/)?hot-rs-launcher(?:\.exe)? ", line):
                argv = shlex.split(line, comments=True)[1:]
                entries.append(argv)
                examples.add(tuple(argv))
        if p.name.startswith("USER-GUIDE."):
            blocks[p.name] = entries
    assert len(blocks) == 2
    zh, en = blocks["USER-GUIDE.zh-CN.md"], blocks["USER-GUIDE.en.md"]
    assert len(zh) > 40 and zh == en, "bilingual walkthrough examples differ"
    print(
        "PASS",
        len(pages),
        "pages,",
        len(internal),
        "distinct local targets,",
        len(external),
        "well-formed HTTP URLs (no live requests),",
        len(en),
        "matching tutorial commands per language",
        flush=True,
    )
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        game = home / "minecraft"
        env = environment(home)
        env["MC_LAUNCHER_CLIENT_ID"] = "10000000-0203-4531-9012-300000000012"

        def run(*args, ok=True):
            result = subprocess.run(
                [exe, *args],
                cwd=home,
                env=env,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                timeout=12,
            )
            assert (result.returncode == 0) == ok, (
                args,
                result.returncode,
                result.stderr[:360],
            )
            return result.stdout

        # Append --help, never execute mutable or network examples from Markdown.
        # Independently exercise the workflows below with synthetic test data.
        for argv in sorted(examples):
            if argv and argv not in [
                ("--about",),
                ("--launcher-version",),
                ("--help",),
            ]:
                result = run(*argv, "--help")
                assert "Usage:" in result or "USAGE:" in result, argv
        print(
            "PASS",
            len(examples),
            "distinct example invocations checked with the compiled CLI parser",
            flush=True,
        )

        def call(*args, ok=True):
            text = run(*args, "--dir", str(game), ok=ok)
            return json.loads(text) if "--json" in args and ok else text

        assert "Hot-RS-Launcher" in run("--about")
        assert "hot-rs-launcher" in run("--launcher-version")
        assert "--reduced-motion" in run("--help")
        assert (
            call("login", "--manual-callback", "--check", "--json")["registration_verified"]
            is False
        )
        call("offline", "Pixel")
        assert "Pixel" in str(call("accounts", "--json"))
        v = "1.21.4"
        d = make_version(game, v)
        assert call("list-installed", "--json")["instances"][0]["id"] == v
        call("list-java")
        call("list-mods", "-v", v, "--json")
        call("list-saves", "-v", v, "--json")
        java = home / "java"
        java.write_text("""#!/bin/sh
echo 'openjdk version "21.0.4"' >&2
""")
        java.chmod(0o700)
        assert "Pixel" in call(
            "play", "-v", v, "--ram", "4G", "--dry-run", "--java", str(java)
        )
        call("copy-version", "-v", v, "--name", "workshop")
        call("config", "-v", "workshop", "--ram", "4G", "--notes", "Test instance")
        assert "Test instance" in str(call("config", "-v", "workshop", "--json"))
        call("backup", "-v", v, "--with-mods")
        assert v in str(call("list-backups", "--json"))
        archive = next((game / "backups").glob("*.zip"))
        restored = home / "restore-check"
        run("restore-backup", str(archive), "--dir", str(restored))
        assert (restored / "versions" / v / (v + ".json")).read_bytes() == (
            d / (v + ".json")
        ).read_bytes()
        call("remove-version", "-v", "workshop", "--keep-saves", "--dry-run", "--json")
        call("remove-version", "-v", "workshop", ok=False)
        assert (game / "versions" / "workshop" / "workshop.json").exists()
        call("tui", "--lang", "zh", "--no-splash", ok=False)
        call("tui", "--lang", "en", "--reduced-motion", ok=False)
        print(
            "PASS offline profile, Microsoft preflight, synthetic Java preview, JSON listings, instance copy/config, backup and isolated restore, refusal to delete, non-TTY",
            flush=True,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    main(parser.parse_args().binary)
