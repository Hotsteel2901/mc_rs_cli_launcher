#!/usr/bin/env python3
"""Measure the real CLI against reproducible LAN-independent, delayed loopback sockets."""

import argparse, zipfile, collections, hashlib, json, math, os, re, statistics, subprocess, tempfile, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

MIB = 1024**2
PAYLOAD = bytes(range(256)) * (8 * MIB // 256)
HASH = hashlib.sha1(PAYLOAD).hexdigest()
LOCK = threading.Lock()


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def send_body(self, head):
        server = self.server
        scenario = server.scenario
        header = self.headers.get("Range")
        with LOCK:
            server.calls.append(
                (self.command, header, self.path)
                if scenario == "mirror"
                else (self.command, header)
            )
            server.busy += 1
            server.peak = max(server.peak, server.busy)
            if not head:
                server.bodies += 1
            first = server.bodies == 1 and not head
        try:
            time.sleep(0.060)
            if scenario == "mirror" and self.path == "/primary":
                self.send_response(503)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            if scenario == "blocked" and not head:
                self.send_response(403)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            if first and scenario in ("throttle", "postpone"):
                self.send_response(429)
                self.send_header("Retry-After", "90" if scenario == "postpone" else "1")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            start, end = 0, len(PAYLOAD) - 1
            if header and scenario != "ignore":
                match = re.fullmatch(r"bytes=(\d+)-(\d*)", header)
                assert match
                start, end = int(match[1]), int(match[2] or end)
                self.send_response(206)
                self.send_header(
                    "Content-Range",
                    f'bytes {start+(scenario=="bad-range")}-{end}/{len(PAYLOAD)}',
                )
            else:
                self.send_response(200)
            self.send_header("Content-Length", str(end - start + 1))
            self.send_header("Accept-Ranges", "bytes")
            self.end_headers()
            if head:
                return
            if scenario == "drop" and first:
                end = min(end, start + MIB // 2 - 1)
            for i in range(start, end + 1, 65536):
                time.sleep(0.004)
                data = PAYLOAD[i : min(i + 65536, end + 1)]
                if scenario == "corrupt" and i == 0:
                    data = b"!" + data[1:]
                self.wfile.write(data)
        except (ConnectionResetError, BrokenPipeError):
            pass
        finally:
            with LOCK:
                server.busy -= 1

    def do_HEAD(self):
        self.send_body(True)

    def do_GET(self):
        self.send_body(False)


def run(args, scenario):
    with tempfile.TemporaryDirectory() as temp, ThreadingHTTPServer(
        ("127.0.0.1", 0), Fixture
    ) as server:
        server.scenario = scenario
        server.calls = []
        server.busy = server.peak = server.bodies = 0
        t = threading.Thread(
            target=server.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True
        )
        t.start()
        root = Path(temp)
        target = root / "versions" / "fixture"
        target.mkdir(parents=True)
        dest = target / "fixture.jar"
        dest.write_bytes(b"original")
        (target / "fixture.json").write_text(
            json.dumps(
                {
                    "id": "fixture",
                    "mainClass": "Test",
                    "libraries": [],
                    "downloads": {
                        "client": {
                            "url": f"http://127.0.0.1:{server.server_port}/client",
                            "size": len(PAYLOAD),
                            "sha1": HASH,
                        }
                    },
                }
            )
        )
        cli = [
            args.binary,
            "download",
            "-v",
            "fixture",
            "--dir",
            str(root),
            "--no-assets",
            "--official",
            "--threads",
            str(args.threads),
        ]
        if scenario == "mirror":
            pack = root / "fixture.mrpack"
            manifest = {
                "game": "minecraft",
                "formatVersion": 1,
                "name": "Mirror",
                "versionId": "1",
                "dependencies": {"minecraft": "fixture"},
                "files": [
                    {
                        "path": "mods/example.jar",
                        "fileSize": len(PAYLOAD),
                        "hashes": {"sha1": HASH},
                        "downloads": [
                            f"http://127.0.0.1:{server.server_port}/{name}"
                            for name in ["primary", "mirror"]
                        ],
                    }
                ],
            }
            with zipfile.ZipFile(pack, "w") as z:
                z.writestr("modrinth.index.json", json.dumps(manifest))
            cli = [
                args.binary,
                "import-modpack",
                str(pack),
                "--dir",
                str(root),
                "--name",
                "mirror-test",
                "--official",
                "--threads",
                str(args.threads),
            ]
            dest = root / "versions" / "mirror-test" / "mods" / "example.jar"
        if args.single:
            cli.append("--no-chunked")
        if args.limit:
            cli.extend(["--max-speed", args.limit])
        env = {
            k: v
            for k, v in os.environ.items()
            if k.lower() not in ("http_proxy", "https_proxy", "all_proxy")
        }
        begin = time.perf_counter()
        try:
            result = subprocess.run(cli, capture_output=True, env=env, timeout=40)
            elapsed = time.perf_counter() - begin
        finally:
            server.shutdown()
            t.join()
        if scenario == "mirror":
            assert result.returncode == 0 and dest.is_file(), (
                result.stdout,
                result.stderr,
                server.calls,
            )
            assert {row[2] for row in server.calls} == {
                "/primary",
                "/mirror",
            }, server.calls
        digest = hashlib.sha1(dest.read_bytes()).hexdigest()
        if scenario in ("corrupt", "blocked", "postpone"):
            assert result.returncode != 0 and dest.read_bytes() == b"original", scenario
        else:
            assert result.returncode == 0 and digest == HASH, (
                scenario,
                result.stderr,
                digest,
            )
        if scenario == "drop":
            assert any(
                r
                and r.startswith("bytes=")
                and int(r[6:].split("-")[0]) % (2 * MIB) == MIB // 2
                for _, r in server.calls
            ), server.calls
        if scenario == "bad-range":
            assert ("GET", None) in server.calls
        assert sorted(f.name for f in target.iterdir()) == [
            "fixture.jar",
            "fixture.json",
        ]
        return {
            "wall_ms": round(1000 * elapsed, 2),
            "calls": server.calls,
            "peak_server_handlers": server.peak,
            "verified": digest == HASH,
            "original_preserved": dest.read_bytes() == b"original",
        }


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary")
    p.add_argument("--repeat", type=int, default=5)
    p.add_argument("--limit", default="")
    p.add_argument("--single", action="store_true")
    p.add_argument("--threads", type=int, default=4)
    p.add_argument("--scenarios", nargs="+", default=["normal", "drop", "ignore"])
    args = p.parse_args()
    runs = collections.defaultdict(list)
    for _ in range(args.repeat):
        for scenario in args.scenarios:
            runs[scenario].append(run(args, scenario))

    def pct(rows):
        values = sorted(r["wall_ms"] for r in rows)
        return {
            "p50": statistics.median(values),
            "p95": values[math.ceil(0.95 * len(values)) - 1],
            "n": len(values),
        }

    print(
        json.dumps(
            {
                "payload_mib": 8,
                "threads": args.threads,
                "limit": args.limit,
                "single": args.single,
                "ms": {k: pct(v) for k, v in runs.items()},
                "runs": runs,
            },
            indent=2,
        )
    )
