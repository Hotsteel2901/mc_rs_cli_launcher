#!/usr/bin/env python3
"""Linux-only real PTY acceptance: deliberate HTTP denial, F5, cancellation, completion."""

import argparse, hashlib, json, tempfile, threading, time
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from qa_pty import Pty, environment, make_version, setup
from bench_tui import frame, render, quit

BODY = bytes(range(256)) * 8192
DIGEST = hashlib.sha1(BODY).hexdigest()
ID = "1.21.4"


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.server.n += 1
        if self.server.n == 1:
            self.send_response(403)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Length", str(len(BODY)))
        self.end_headers()
        try:
            for i in range(0, len(BODY), 16384):
                time.sleep(0.014)
                self.wfile.write(BODY[i : i + 16384])
        except (ConnectionResetError, BrokenPipeError):
            pass


def main(args):
    out = Path(args.shots)
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(
        ("127.0.0.1", 0), Fixture
    ) as s:
        s.n = 0
        threading.Thread(target=s.serve_forever, daemon=True).start()
        home = Path(tmp)
        game = home / "演示"
        setup(game)
        d = make_version(game)
        target = d / (ID + ".jar")
        original = target.read_bytes()
        data = json.loads((d / (ID + ".json")).read_text())
        data["downloads"]["client"].update(
            url=f"http://127.0.0.1:{s.server_port}/client", sha1=DIGEST, size=len(BODY)
        )
        (d / (ID + ".json")).write_text(json.dumps(data))
        (game / "version_manifest_v2.json").write_text(
            json.dumps(
                {
                    "latest": {"release": ID, "snapshot": ID},
                    "versions": [
                        {
                            "id": ID,
                            "type": "release",
                            "releaseTime": "2026-01-01",
                            "url": f"http://127.0.0.1:{s.server_port}/local",
                        }
                    ],
                }
            )
        )
        with Pty(
            [args.binary, "tui", "--dir", str(game), "--official"],
            environment(home),
            110,
            32,
        ) as t:

            def capture(name):
                path = out / name
                screen = render(bytes(t.data), *t.size, path)
                return "\n".join(screen.display)

            def wait(check, timeout=5):
                end = time.perf_counter() + timeout
                while time.perf_counter() < end and not check():
                    t.drain(0.05)
                if not check():
                    raise AssertionError((s.n, capture("unexpected")))

            def choose():
                t.send("n")
                t.drain(0.45)
                t.send("\r")
                t.drain(0.18)
                t.send("\r")
                t.drain(0.18)

            frame(t)
            t.drain(0.18)
            choose()
            wait(lambda: s.n == 1)
            t.drain(0.25)
            assert target.read_bytes() == original
            failed_screen = capture("download-error")
            assert "F5" in failed_screen and "HTTP 403" in failed_screen, failed_screen
            print("PASS denied download preserved previous JAR; F5 visible", flush=True)
            t.send(b"\x1b[15~")
            wait(lambda: s.n >= 2)
            t.drain(0.45)
            progress_screen = capture("download-progress")
            assert (
                "[c]" in progress_screen and "任务进行中" in progress_screen
            ), progress_screen
            t.send("c")
            t.drain(0.6)
            assert target.read_bytes() == original
            assert sorted(p.name for p in d.iterdir()) == [
                ID + ".jar",
                ID + ".json",
            ], list(d.iterdir())
            print(
                "PASS F5 retried, c cancelled a real transfer, no temporary residue",
                flush=True,
            )
            choose()
            wait(lambda: hashlib.sha1(target.read_bytes()).hexdigest() == DIGEST)
            t.drain(0.22)
            capture("download-complete")
            quit(t)
            assert s.n == 3
            print("PASS re-entry and SHA-1 verified completion; terminal restored")
        s.shutdown()


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary")
    p.add_argument("--shots", required=True)
    main(p.parse_args())
