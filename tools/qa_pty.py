"""Linux PTY driver. Only synthetic profiles and temporary game directories are used."""

import fcntl, os, pty, select, signal, struct, subprocess, termios, time, json, zipfile
from pathlib import Path


def make_version(game, name="1.21.4"):
    d = game / "versions" / name
    d.mkdir(parents=True, exist_ok=True)
    placeholder = lambda key: "$" + "{" + key + "}"
    (d / (name + ".json")).write_text(
        json.dumps(
            {
                "id": name,
                "type": "release",
                "mainClass": "SyntheticMain",
                "libraries": [],
                "javaVersion": {"majorVersion": 17 if name == "1.20.1" else 21},
                "downloads": {"client": {"url": "http://127.0.0.1:1/never-used"}},
                "arguments": {
                    "game": [
                        "--username",
                        placeholder("auth_player_name"),
                        "--uuid",
                        placeholder("auth_uuid"),
                        "--userType",
                        placeholder("user_type"),
                        "--accessToken",
                        placeholder("auth_access_token"),
                    ]
                },
            }
        )
    )
    with zipfile.ZipFile(d / (name + ".jar"), "w") as z:
        z.writestr("fixture", "offline")
    return d


def environment(home):
    env = {
        k: v
        for k, v in os.environ.items()
        if not (
            k.startswith(
                (
                    "MC_LAUNCHER_",
                    "HOT_RS_",
                    "CURSEFORGE_",
                    "JAVA_TOOL_OPTIONS",
                    "_JAVA_OPTIONS",
                )
            )
            or k.lower()
            in ("https_proxy", "http_proxy", "all_proxy", "dbus_session_bus_address")
        )
    }
    env.pop("NO_COLOR", None)
    env.update(
        COLORTERM="truecolor",
        HOME=str(home),
        TERM="xterm-256color",
        LANG="C.UTF-8",
        MC_LAUNCHER_ALLOW_FILE_STORE="1",
        PYTHONDONTWRITEBYTECODE="1",
    )
    return env


def setup(game, active="1.21.4", motion=False):
    game.mkdir(parents=True, exist_ok=True)
    key = game / "launcher_secrets.key"
    if not key.exists():
        key.write_text(os.urandom(64).hex())
        key.chmod(0o600)
    (game / "launcher_tui.json").write_text(
        json.dumps(
            dict(
                language="zh",
                splash=False,
                reduced_motion=not motion,
                active_version=active,
            )
        )
    )


class Pty:
    def __init__(self, cmd, env, width=116, height=34):
        self.fd, self.slave = pty.openpty()
        self.before = termios.tcgetattr(self.slave)
        self.resize(width, height)
        self.data = bytearray()
        self.start = time.perf_counter()
        self.p = subprocess.Popen(
            cmd,
            stdin=self.slave,
            stdout=self.slave,
            stderr=self.slave,
            env=env,
            start_new_session=True,
        )

    def resize(self, width, height):
        fcntl.ioctl(
            self.slave, termios.TIOCSWINSZ, struct.pack("HHHH", height, width, 0, 0)
        )
        self.size = (width, height)
        if hasattr(self, "p"):
            os.kill(self.p.pid, signal.SIGWINCH)

    def poll(self, timeout):
        if select.select([self.fd], [], [], max(0, timeout))[0]:
            b = os.read(self.fd, 65536)
            self.data.extend(b)
            return b
        return b""

    def drain(self, seconds=0.12):
        end = time.perf_counter() + seconds
        while time.perf_counter() < end:
            if not self.poll(end - time.perf_counter()):
                break

    def expect(self, needle, start=0, timeout=7):
        if isinstance(needle, str):
            needle = needle.encode()
        end = time.perf_counter() + timeout
        while not self.data.find(needle, start) >= 0:
            if time.perf_counter() >= end or self.p.poll() is not None:
                raise AssertionError((needle, self.p.poll(), bytes(self.data[-600:])))
            self.poll(min(0.08, end - time.perf_counter()))
        return time.perf_counter()

    def send(self, b):
        pos = len(self.data)
        os.write(self.fd, b.encode() if isinstance(b, str) else b)
        return pos

    def line(self, x):
        return self.send(x + "\r")

    def finish(self, success=True):
        end = time.perf_counter() + 7
        while self.p.poll() is None and time.perf_counter() < end:
            self.poll(0.025)
        self.drain(0.025)
        assert self.p.poll() is not None and (self.p.returncode == 0) == success, (
            self.p.poll(),
            bytes(self.data[-700:]),
        )
        assert termios.tcgetattr(self.slave) == self.before, "terminal not restored"
        return bytes(self.data)

    def __enter__(self):
        return self

    def __exit__(self, *args):
        if self.p.poll() is None:
            self.p.kill()
            self.p.wait()
        os.close(self.fd)
        os.close(self.slave)
