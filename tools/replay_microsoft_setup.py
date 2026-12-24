#!/usr/bin/env python3
"""Real Linux PTY tests for a build without an embedded registration.
Never invoke a live OAuth endpoint. Use generated, isolated workspaces only.
"""

import argparse, json, subprocess, tempfile
from pathlib import Path
import pyte
from qa_pty import Pty, environment, make_version, setup
from bench_tui import render, quit

APP = "10000000-0203-4531-9012-300000000012"
OTHER = "20000000-0203-4531-9012-300000000012"
SETTING = "launcher_microsoft_client_id.txt"
ACCOUNT = "launcher_accounts.json"
ENV = "MC_LAUNCHER_CLIENT_ID"


def run(opt):
    exe = str(Path(opt.binary).resolve())
    out = Path(opt.shots)
    out.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        env = environment(home)
        game = home / "演示"
        setup(game, "1.20.1")
        make_version(game, "1.20.1")
        saved = game / SETTING

        def cli(directory, *args, ok=True, custom=env):
            result = subprocess.run(
                [exe, *args, "--json", "--dir", str(directory)],
                env=custom,
                capture_output=True,
                stdin=subprocess.DEVNULL,
                timeout=7,
            )
            assert (result.returncode == 0) == ok, (args, result.stderr)
            assert not any(
                value.encode() in result.stdout + result.stderr
                for value in [APP, OTHER, "private-error"]
            )
            return json.loads(result.stdout)

        def view(t, keys=b"", shot=None):
            if keys:
                t.send(keys)
            t.expect("Hot-RS")
            t.drain(0.30)
            raw = bytes(t.data)
            assert not any(
                value.encode() in raw
                for value in [
                    APP,
                    OTHER,
                    "private-error",
                    "/authorize?",
                    "Waiting for browser authorization",
                ]
            )
            screen = pyte.Screen(*t.size)
            pyte.ByteStream(screen).feed(raw)
            if shot:
                render(raw, *t.size, out / shot)
            return "\n".join(screen.display)

        def tui(lang):
            return [
                exe,
                "tui",
                "--lang",
                lang,
                "--no-splash",
                "--reduced-motion",
                "--dir",
                str(game),
            ]

        assert (
            cli(game, "microsoft-client")["client_id_source"] == "missing"
        ), "Use a stock build without embedded credentials."
        assert not cli(game, "login", "--manual-callback", "--check", ok=False)["network"]
        with Pty(tui("zh"), env, 52, 16) as t:
            view(t)
            assert "还没有账号" in view(t, "\r", "zh-accounts")
            assert "尚未设置" in view(t, "m", "zh-setup")
            assert "set -gx" in view(t, b"\x1b[F", "zh-fish")
            assert "身份验证" in view(t, b"\x1b[H")
            assert "UUID 格式错误" in view(t, "\rprivate-error\r", "zh-invalid")
            view(t, b"\x1b")
            assert not saved.exists() and not (game / ACCOUNT).exists()
            view(t, "i\r")
            view(t, b"\x1b[200~" + APP.encode() + b"\x1b[201~")
            assert "保存的 ID" in view(t, "\r", "zh-saved")
            assert saved.read_text() == APP
            assert "手动回调" in view(t, "m", "zh-choices")
            view(t, b"\x1b[B")
            view(t, b"\x1b")
            quit(t)
        assert not (game / ACCOUNT).exists()
        for options in [[], ["--manual-callback"]]:
            state = cli(game, "login", "--check", *options)
            assert (
                state["client_id_source"] == "saved"
                and state["client_id_format_valid"]
                and not state["registration_verified"]
                and not state["network"]
            )
        assert cli(home / "other", "microsoft-client")["client_id_source"] == "missing"
        print(
            "PASS 52x16 zh · no account, setup, Home/End, invalid, Esc, masked paste, saved, chooser, both new-process preflights, directory isolation",
            flush=True,
        )
        with Pty(tui("en"), env, 110, 32) as t:
            view(t)
            assert "Manual callback" in view(t, "5m")
            assert "Using ID saved" in view(t, "i", "en-setup")
            assert "Replace saved" in view(t, "\r" + OTHER + "\r", "en-confirm")
            view(t, "n")
            assert saved.read_text() == APP
            view(t, "i\r" + OTHER + "\ry")
            assert saved.read_text() == OTHER
            assert "Clear saved" in view(t, "x")
            view(t, b"\x1b")
            assert saved.read_text() == OTHER
            view(t, "i\r")
            view(t, b"\x03")
            assert t.p.poll() is None
            quit(t)
        for override in ["", "private-error", APP]:
            custom = dict(env, MC_LAUNCHER_CLIENT_ID=override)
            valid = override == APP
            status = cli(game, "login", "--check", ok=valid, custom=custom)
            assert (
                status["client_id_source"] == "environment"
                and status["saved_client"]
                and status["client_id_format_valid"] == valid
            )
            assert not cli(
                game, "microsoft-client", APP, "--yes", ok=False, custom=custom
            )["ok"]
            with Pty(tui("zh"), custom, 52, 16) as t:
                view(t)
                current = view(
                    t,
                    "5i" if valid else "5m",
                    "zh-override" if override == "" else None,
                )
                assert (
                    "环境变量" in current and "set -e MC_LAUNCHER_CLIENT_ID" in current
                )
                assert "回车 设置" not in current
                view(t, b"\x1b")
                quit(t)
            assert saved.read_text() == OTHER
        print(
            "PASS 110x32 en · reopen, replacement and clear confirmation, Ctrl+C; valid/empty/malformed overrides block hidden writes",
            flush=True,
        )
        with Pty(tui("zh"), env, 80, 22) as t:
            view(t)
            assert "尚未设置" in view(t, "5ixy", "zh-cleared")
            assert not saved.exists()
            view(t, "a")
            view(t, b"\x1b")
            assert not (game / ACCOUNT).exists()
            view(t, "maPixel\r")
            assert cli(game, "accounts")["default"] == "offline"
            quit(t)
        data = cli(game, "accounts")
        data["accounts"]["msa"] = dict(
            type="msa", username="Example", uuid="a" * 32, expires_at=0.0
        )
        data["default"] = "msa"
        (game / ACCOUNT).write_text(json.dumps(data))
        with Pty(tui("zh"), env, 80, 22) as t:
            view(t)
            expired = view(t, "\r", "zh-expired")
            assert "尚未设置" in expired and "会话需续期" in expired
            view(t, b"\x1b")
            quit(t)
        assert cli(game, "accounts") == data
        print(
            "PASS 80x22 zh · explicit offline creation, expired Microsoft account returns to setup without falling back to saved offline profile",
            flush=True,
        )

        for selection, lang in [("4", "zh"), ("2", "en"), ("5", "en"), ("3", "en")]:
            directory = home / ("wizard-" + selection)
            with Pty(
                [exe, "wizard", "--dir", str(directory), "--lang", lang], env, 90, 30
            ) as t:
                for step in [
                    "Experience mode",
                    "Run mirror speedtest",
                    "Download source",
                    "设置账号" if lang == "zh" else "Account setup",
                ]:
                    t.expect(step)
                    t.line(selection if step in ["设置账号", "Account setup"] else "")
                if selection != "3":
                    t.expect("https://entra.microsoft.com/")
                    t.expect("不回显" if lang == "zh" else "hidden; Enter skips")
                    if selection == "2":
                        t.send(b"\x1b")
                    else:
                        pos = t.line("private-error")
                        t.expect("格式错误" if lang == "zh" else "Invalid UUID", pos)
                        # Wait until the next raw input prompt before sending the UUID.
                        t.expect("不回显" if lang == "zh" else "hidden; Enter skips", pos)
                        t.line(APP)
                        t.expect("已保存客户端" if lang == "zh" else "Client ID saved")
                        if selection == "4":
                            t.expect("现在发起")
                            t.line("n")
                t.expect("Memory allocation")
                t.line("")
                t.expect("Download a Minecraft")
                t.line("skip")
                raw = t.finish()
                assert not any(
                    v.encode() in raw
                    for v in [APP, "private-error", "/authorize?", "Waiting for browser authorization"]
                )
                assert not (directory / ACCOUNT).exists()
                assert (directory / SETTING).exists() == (selection in ["4", "5"])
        print(
            "PASS bilingual wizard · manual callback then no authorization, browser Esc, setup only, skip, masked invalid input, restored terminals",
            flush=True,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--shots", required=True)
    run(parser.parse_args())
