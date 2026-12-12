#!/usr/bin/env python3
"""Exercise both TUI languages, focus and fallbacks on Linux PTYs with no real profile."""

import argparse, re, subprocess, tempfile
from pathlib import Path
from qa_pty import Pty, environment, make_version, setup
from bench_tui import render, quit


def main(args):
    exe = str(Path(args.binary).resolve())
    out = Path(args.shots)
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for lang, theme, mode, colors, w, h in [
            ("en", "emerald", "standard", "rgb", 116, 34),
            ("zh", "nord", "standard", "indexed", 52, 16),
            ("en", "tokyo", "expert", "mono", 52, 16),
            ("zh", "catppuccin", "guided", "rgb", 76, 22),
            ("en", "classic", "guided", "fallback", 80, 24),
        ]:
            env = environment(root)
            game = root / ("工作室-" + theme)
            setup(game)
            if colors == "indexed":
                env.pop("COLORTERM")
            if colors == "mono":
                env["NO_COLOR"] = "1"
            if colors == "fallback":
                env.pop("COLORTERM")
                env["TERM"] = "vt100"
            cmd = [
                exe,
                "tui",
                "--lang",
                lang,
                "--mode",
                mode,
                "--theme",
                theme,
                "--dir",
                str(game),
                "--no-splash",
                "--reduced-motion",
            ]
            tag = f"{lang}-{colors}-{theme}"

            def capture(t, name, keys=None):
                if keys is not None:
                    t.send(keys)
                t.drain(0.24)
                raw = bytes(t.data)
                view = render(raw, w, h, out / (tag + "-" + name))
                text = "\n".join(view.display)
                assert "Hot-RS" in text and "�" not in text, text
                if colors != "rgb":
                    assert not re.search(rb"(?:38|48);2;", raw), colors
                    if colors == "indexed":
                        assert re.search(rb"(?:38|48);5;", raw), colors
                    else:
                        assert not re.search(rb"(?:38|48);5;", raw), colors
                return text

            with Pty(cmd, env, w, h) as t:
                start = capture(t, "first")
                assert (
                    "No instance yet" if lang == "en" else "没有游戏实例"
                ) in start, start
                if mode == "guided":
                    assert ("4. Launch" if lang == "en" else "4. 启动") in start, start
                accounts = capture(t, "accounts-empty", "5")
                assert "Microsoft" in accounts
                assert ("Offline" if lang == "en" else "离线档案") in accounts
                assert ("External" if lang == "en" else "外置账号") in accounts
                if w == 52:
                    assert ("[5 Accounts]" if lang == "en" else "[5 账号]") in accounts
                quit(t)
            for version in ["1.21.4", "红石试验田-夜间村庄-🌲", "1.20.1"]:
                make_version(game, version)
            subprocess.run(
                [exe, "offline", "Pixel", "--dir", str(game)],
                env=env,
                capture_output=True,
                check=True,
            )
            with Pty(cmd, env, w, h) as t:
                home = capture(t, "home")
                assert "Pixel" in home and "1.21.4" in home and "Java" in home, home
                tab = capture(t, "versions", "\t")
                assert ("INSTALLED" if lang == "en" else "版本") in tab, tab
                filt = capture(t, "filter", "f红石")
                assert (
                    "红石" in filt and ("keep" if lang == "en" else "保留") in filt
                ), filt
                home = capture(t, "reverse-tab", b"\r\x1b[Z")
                assert ("LAUNCH DECK" if lang == "en" else "启动台") in home, home
                help_text = capture(t, "help", "?")
                assert ("HELP" if lang == "en" else "帮助") in help_text, help_text
                t.send(b"\x1b")
                t.drain(0.14)
                quit(t)
            print(
                "PASS",
                tag,
                f"{w}x{h}",
                "empty → accounts → home → Tab → CJK filter → Shift+Tab → help → restored",
                flush=True,
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--shots", required=True)
    main(parser.parse_args())
