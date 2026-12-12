#!/usr/bin/env python3
"""Measure real PTYs on Linux. Terminal PNGs come solely from captured ANSI cells.
Python + pyte, Pillow and Noto Sans CJK are needed for --shots only."""

import argparse, json, math, os, statistics, subprocess, tempfile, time
from pathlib import Path
from qa_pty import environment, make_version, setup, Pty

FRAME = b"\x1b[0m\x1b[?25l"


def frame(t, start=0):
    end = time.perf_counter() + 5
    while True:
        idx = t.data.find(FRAME, start)
        if idx >= 0:
            if idx - start > 75:
                return time.perf_counter()
            start = idx + len(FRAME)
        elif time.perf_counter() > end:
            raise RuntimeError(bytes(t.data[-300:]))
        else:
            t.poll(0.05)


def key(t, v):
    start = time.perf_counter()
    pos = t.send(v)
    return (frame(t, pos) - start) * 1000


def process(pid):
    p = Path("/proc") / str(pid)
    fields = (p / "stat").read_text().split()
    cpu_ms = sum(int(fields[i]) for i in (13, 14)) * 1000 / os.sysconf("SC_CLK_TCK")
    rss_kib = (
        int((p / "statm").read_text().split()[1]) * os.sysconf("SC_PAGE_SIZE") // 1024
    )
    return cpu_ms, rss_kib


def stats(values):
    return dict(
        n=len(values),
        p50=round(statistics.median(values), 3),
        p95=round(sorted(values)[math.ceil(len(values) * 0.95) - 1], 3),
    )


def quit(t):
    t.send("q")
    t.drain(0.06)
    if t.p.poll() is None:
        t.send("y")
    t.finish()


def main(args):
    exe = str(Path(args.binary).resolve())
    results = {}
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        env = environment(root)
        for count in (1, args.list):
            game = root / f"fixture_{count}"
            setup(game, motion=True)
            for i in range(count):
                name = "1.21.4" if i == 0 else f"测试实例-{i:04}"
                make_version(game, name)
            subprocess.run(
                [exe, "offline", "Pixel", "--dir", str(game)],
                env=env,
                check=True,
                capture_output=True,
            )
            data = {k: [] for k in ("first_ms", "versions_ms", "down_ms", "rss_kib")}
            idle = []
            for n in range(args.repeat):
                with Pty([exe, "tui", "--dir", str(game)], env) as t:
                    rendered = frame(t)
                    assert b"Hot-RS" in t.data
                    data["first_ms"].append(round(1000 * (rendered - t.start), 3))
                    if not n:
                        t.drain(3.25)
                        for _ in range(args.idle_windows):
                            tick, rss = process(t.p.pid)
                            pos = len(t.data)
                            start = time.perf_counter()
                            t.drain(2)
                            after, _rss = process(t.p.pid)
                            idle.append(
                                dict(
                                    seconds=round(time.perf_counter() - start, 4),
                                    cpu_ms=round(after - tick, 3),
                                    bytes=len(t.data) - pos,
                                    rss_kib=rss,
                                )
                            )
                    data["versions_ms"].append(round(key(t, "2"), 3))
                    if count > 1:
                        t.send(b"\x1b[H")
                        t.drain(0.08)
                        for _ in range(5):
                            data["down_ms"].append(round(key(t, b"\x1b[B"), 3))
                    data["rss_kib"].append(process(t.p.pid)[1])
                    quit(t)
            results[str(count)] = {
                "stats": {k: stats(v) for k, v in data.items() if v},
                "samples": data,
                "idle": idle,
            }
    print(
        json.dumps(
            {
                "size": "116x34",
                "clock_ticks_per_second": os.sysconf("SC_CLK_TCK"),
                "datasets": results,
            },
            indent=2,
        )
    )


def render(raw, w, h, target):
    import pyte
    from PIL import Image, ImageDraw, ImageFont

    # pyte Track cells only. No overlays, UI reconstruction or post-edited labels.
    screen = pyte.Screen(w, h)
    pyte.ByteStream(screen).feed(raw)

    def color(value, default):
        if len(value) == 6 and all(c in "abcdef0123456789" for c in value.lower()):
            return "#" + value
        return default

    cw, ch = 11, 24
    base = Path("/usr/share/fonts")
    fonts = {}
    for bold in [False, True]:
        fonts[(False, bold)] = ImageFont.truetype(
            str(
                base
                / (
                    "truetype/dejavu/DejaVuSansMono"
                    + ("-Bold" if bold else "")
                    + ".ttf"
                )
            ),
            17,
        )
        fonts[(True, bold)] = ImageFont.truetype(
            str(
                base
                / (
                    "opentype/noto/NotoSansCJK-"
                    + ("Bold" if bold else "Regular")
                    + ".ttc"
                )
            ),
            18,
            index=2,
        )
    image = Image.new("RGB", (w * cw, h * ch), "#10161e")
    d = ImageDraw.Draw(image)
    for y, line in enumerate(screen.buffer[i] for i in range(h)):
        for x in range(w):
            cell = line[x]
            fg = color(cell.fg, "#d6e1ef")
            bg = color(cell.bg, "#10161e")
            if cell.reverse:
                fg, bg = bg, fg
            if cell.data:
                end = x + 2 if x + 1 < w and not line[x + 1].data else x + 1
                d.rectangle([x * cw, y * ch, end * cw - 1, y * ch + ch - 1], bg)
                if cell.data != " ":
                    face = fonts[(end - x == 2, cell.bold)]
                    try:
                        d.text(
                            (x * cw, y * ch + 18),
                            cell.data,
                            font=face,
                            fill=fg,
                            anchor="ls",
                        )
                    except ValueError:
                        pass
                if cell.underscore:
                    d.line([x * cw, y * ch + 21, end * cw - 1, y * ch + 21], fg)
    image.save(target.with_suffix(".png"))
    target.with_suffix(".txt").write_text("\n".join(screen.display) + "\n")
    target.with_suffix(".ansi").write_bytes(raw)
    return screen


def shots(args):
    exe = str(Path(args.binary).resolve())
    out = Path(args.shots)
    out.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        env = environment(root)
        game = root / "像素工坊"
        setup(game)

        def capture(t, name, start=0):
            t.drain(0.16)
            return render(bytes(t.data[start:]), *t.size, out / name)

        with Pty(
            [exe, "tui", "--dir", str(game), "--mode", "guided"], env, 76, 22
        ) as t:
            frame(t)
            capture(t, "guided-empty")
            quit(t)
        for name in [
            "1.21.4",
            "1.20.1",
            "生存服-测试实例-长名称-夜间村庄",
            "工坊-建筑与红石",
        ]:
            make_version(game, name)
        subprocess.run(
            [exe, "offline", "Pixel", "--dir", str(game)],
            env=env,
            capture_output=True,
            check=True,
        )
        for mode, theme, w, h in [
            ("standard", "emerald", 116, 34),
            ("guided", "catppuccin", 72, 22),
            ("expert", "tokyo", 130, 37),
            ("standard", "nord", 52, 16),
            ("standard", "classic", 84, 25),
        ]:
            with Pty(
                [exe, "tui", "--dir", str(game), "--mode", mode, "--theme", theme],
                env,
                w,
                h,
            ) as t:
                frame(t)
                capture(t, f"home-{theme}")
                key(t, "2")
                capture(t, f"versions-{theme}")
                key(t, "5")
                capture(t, f"accounts-{theme}")
                if theme == "emerald":
                    key(t, "4")
                    capture(t, "content")
                    key(t, ":")
                    capture(t, "palette")
                    t.send(b"\x1b")
                    t.drain(0.18)
                    pos = len(t.data)
                    t.resize(40, 12)
                    frame(t, pos)
                    capture(t, "resize-small", pos)
                    pos = len(t.data)
                    t.resize(76, 24)
                    frame(t, pos)
                    capture(t, "resize-restored", pos)
                quit(t)
        print(
            f"Captured {len(list(out.glob('*.png')))} PTY frames (5 themes, 3 modes, resize, CJK, empty, palette)"
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--shots")
    parser.add_argument("--repeat", type=int, default=10)
    parser.add_argument("--list", type=int, default=240)
    parser.add_argument("--idle-windows", type=int, default=2)
    args = parser.parse_args()
    if args.shots:
        shots(args)
    else:
        main(args)
