"""Offline CLI → TUI → CLI instance selection and override round trip."""
import json
import pyte
import subprocess
import sys
import tempfile
from pathlib import Path

from qa_pty import Pty, environment, make_version, setup
from bench_tui import quit, render


def run(binary, shots=None):
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        game = home / "游戏目录"
        env = environment(home)
        setup(game)
        cmd = [str(Path(binary).resolve()), "--dir", str(game)]
        for name in ["1.21.4", "1.20.1"]:
            folder = make_version(game, name) / "mods"
            folder.mkdir()
            (folder / f"sample-{name}.jar").write_bytes(b"fixture")

        def cli(*args):
            return json.loads(subprocess.check_output(cmd + [*args, "--json"], env=env))

        def visible(text):
            t.drain(.28)
            screen = pyte.Screen(*t.size)
            pyte.ByteStream(screen).feed(bytes(t.data))
            assert text in "\n".join(screen.display), (text, screen.display)

        def snapshot(name):
            t.drain(.25)
            if shots:
                render(bytes(t.data), *t.size, Path(shots) / (name + ".png"))

        assert cli("select", "1.20.1")["active_version"] == "1.20.1"
        with Pty(cmd + ["tui", "--lang", "zh"], env, 112, 32) as t:
            t.expect("1.20.1")
            t.send("3")
            t.expect("sample-1.20.1")
            snapshot("instance-mods")
            t.send("\x1b[18~")  # F7
            visible("独立内存")
            snapshot("instance-settings")
            t.send("\r")
            visible("实例内存覆盖")
            t.send("3G\r")
            t.drain(.35)
            assert cli("config")["ram_mb"] == 3072
            assert not cli("config", "1.21.4")["has_overrides"]
            t.send("4\x1b[19~")  # Content, F8
            visible("options.txt")
            t.send("\r")
            t.drain(.35)
            assert (game / "versions/1.20.1/options.txt").is_file()
            assert not (game / "versions/1.21.4/options.txt").exists()
            t.send("\x1b[17~")  # F6
            visible("选择当前实例")
            t.send("\r")
            t.drain(.25)
            assert cli("select")["active_version"] == "1.20.1"
            t.send("\x1b[17~1.21.4\r")
            t.drain(.35)
            assert cli("select")["active_version"] == "1.21.4"
            t.send("3")
            visible("sample-1.21.4")
            t.send("\x1bOQ")
            visible("全部操作")
            t.send("select\r\r1.20.1\r")
            t.drain(.28)
            t.send("\x1b[21~")
            visible("确认执行")
            pos = t.send("\x1b[21~")
            t.expect("select", pos)
            t.drain(.25)
            t.send("\r")
            visible("sample-1.20.1")
            assert cli("select")["active_version"] == "1.20.1"
            quit(t)
        print("PASS selection, F7 RAM, F8 preset, F6 switch, F2 reload")


if __name__ == "__main__":
    run(*sys.argv[1:])
