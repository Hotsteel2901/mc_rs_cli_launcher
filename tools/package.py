#!/usr/bin/env python3
"""Build-host package verification only: no signing, uploading, git operations or publication."""

import argparse, hashlib, os, platform, re, subprocess, tempfile, tomllib, zipfile
from pathlib import Path


def package(output):
    root = Path(__file__).resolve().parents[1]
    cargo = tomllib.loads((root / "Cargo.toml").read_text())["package"]
    os_name = {"Darwin": "macos", "Windows": "windows", "Linux": "linux"}[
        platform.system()
    ]
    cpu = {
        "x86_64": "x86_64",
        "amd64": "x86_64",
        "aarch64": "aarch64",
        "arm64": "aarch64",
    }[platform.machine().lower()]
    binary_name = cargo["name"] + (".exe" if os.name == "nt" else "")
    path = (
        Path(os.environ.get("CARGO_TARGET_DIR", root / "target"))
        / "release"
        / binary_name
    )
    if not path.is_file():
        raise RuntimeError("Build the native locked release binary first")
    stem = f"{cargo['name']}-{cargo['version']}-{os_name}-{cpu}"
    if not re.fullmatch(r"[.\w+-]+", stem):
        raise RuntimeError("Invalid package name")
    output.mkdir(parents=True, exist_ok=True)
    archive = output / (stem + ".zip")
    with zipfile.ZipFile(
        archive, "x", compression=zipfile.ZIP_DEFLATED, compresslevel=9
    ) as z:
        z.write(path, binary_name)
        for name in [
            "LICENSE",
            "README.md",
            "README.en.md",
            "docs/USER-GUIDE.en.md",
            "docs/USER-GUIDE.zh-CN.md",
            "docs/REPRODUCE.md",
            "docs/VALIDATION.md",
            "icon.png",
            "docs/MICROSOFT.md",
            "docs/TUI.md",
            "docs/images/dashboard-en.png",
            "docs/images/dashboard-zh.png",
            "docs/images/download-error.png",
            "docs/images/compact-zh.png",
            "docs/SERVICES.md",
        ]:
            z.write(root / name, name)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    checksum = archive.with_suffix(".zip.sha256")
    with checksum.open("x", newline="\n", encoding="ascii") as f:
        f.write(f"{digest}  {archive.name}\n")
    with tempfile.TemporaryDirectory() as tmp, zipfile.ZipFile(archive) as z:
        if z.testzip() is not None:
            raise RuntimeError("CRC check failed")
        extracted = Path(z.extract(binary_name, tmp))
        extracted.chmod(0o755)
        result = subprocess.check_output(
            [str(extracted), "--launcher-version"], text=True
        )
        if cargo["version"] not in result:
            raise RuntimeError("Version mismatch")
        if (
            hashlib.sha256(extracted.read_bytes()).digest()
            != hashlib.sha256(path.read_bytes()).digest()
        ):
            raise RuntimeError("Binary mismatch")
        if (
            hashlib.sha256(archive.read_bytes()).hexdigest()
            != checksum.read_text().split()[0]
        ):
            raise RuntimeError("Checksum mismatch")
    print("Verified", archive.name, digest)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", type=Path, default=Path("dist"))
    package(p.parse_args().out)
