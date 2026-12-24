#!/usr/bin/env python3
"""Real CLI + TUI; no network account, OS credential, real key, JVM or Minecraft required.
Requires an unmodified authlib-injector 1.2.8 build 56 JAR on disk; it is hashed but never loaded.
"""

import argparse, base64, hashlib, io, json, os, shutil, subprocess, tempfile, threading, time, zipfile
from pathlib import Path
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
from urllib.parse import urlsplit, parse_qs
from qa_pty import Pty, setup, make_version, environment

PLAYER = {"id": "d1e6b7c872184620b10879301908c519", "name": "Pixel"}
ALT = {"id": "07e71f82f3c04eec9e47ffae617fe3d2", "name": "Other"}
PASS = "synthetic-hidden-only"
TOKEN = "fixture-session-123"
KEY = "do-not-forward-this-synthetic-key"
ID = "1.21.4"
PIN = "9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10"


def zipped(name, data):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr(name, data)
    return buf.getvalue()


def check_secret(raw):
    assert all(
        marker.encode() not in raw for marker in (PASS, TOKEN, KEY)
    ), "secret was exposed"


PACK = json.dumps(
    {
        "manifestType": "minecraftModpack",
        "manifestVersion": 1,
        "name": "LocalPack",
        "version": "0.1",
        "minecraft": {"version": ID, "modLoaders": []},
        "files": [],
        "overrides": "overrides",
    }
)
FILES = {
    1: (
        6,
        "mod.jar",
        zipped("fabric.mod.json", '{"schemaVersion":1,"id":"test","version":"1"}'),
    ),
    2: (
        12,
        "resources.zip",
        zipped("pack.mcmeta", '{"pack":{"pack_format":46,"description":"Test"}}'),
    ),
    3: (6552, "shader.zip", zipped("shaders/shaders.properties", "test=true")),
    4: (4471, "pack.zip", zipped("manifest.json", PACK)),
}


def project(i):
    return {
        "gameId": 432,
        "id": i,
        "name": "Pixel " + str(i),
        "summary": "本机演示 · local",
        "downloadCount": 42,
        "classId": FILES.get(i, FILES[1])[0],
        "allowModDistribution": i != 5,
    }


def artifact(i, n):
    kind, name, data = FILES.get(i, FILES[1])
    if i == 1 and n != 101:
        name = "candidate-" + str(n) + ".jar"
    if i == 10:
        data = b"not a jar"
    if i == 11:
        name = "../escape.jar"
    return {
        "id": n,
        "modId": i,
        "gameId": 432,
        "fileName": name,
        "isAvailable": i != 12,
        "fileLength": len(data),
        "gameVersions": [ID, "Fabric"] if i != 13 else ["1.21.1", "Quilt"],
        "hashes": [
            {"algo": 1, "value": "0" * 40 if i == 9 else hashlib.sha1(data).hexdigest()}
        ],
        "downloadUrl": None if i == 6 else f"{ORIGIN}/cdn/{i}/{n}",
        "releaseType": 1,
        "dependencies": [{"modId": 42, "relationType": 3}],
    }


class Server(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def reply(self, data=None, status=200, headers=None):
        b = (
            data
            if isinstance(data, bytes)
            else b"" if data is None else json.dumps(data).encode()
        )
        self.send_response(status)
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.send_header(
            "Content-Type",
            (
                "application/octet-stream"
                if isinstance(data, bytes)
                else "application/json"
            ),
        )
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def do_POST(self):
        path = self.path.split("/")[-1]
        calls.append(path)
        if self.headers.get("x-api-key") is not None:
            violations.append("key in account endpoint")
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if not self.path.startswith("/provider/authserver/"):
            return self.reply(None, 404)
        if path == "authenticate":
            if body.get("password") != PASS:
                violations.append("unexpected dummy password")
            if body["username"] == "bad":
                return self.reply({"errorMessage": PASS}, 403)
            out = {"accessToken": TOKEN, "clientToken": body["clientToken"]}
            if body["username"] == "many":
                out["availableProfiles"] = [ALT, PLAYER]
            else:
                out["selectedProfile"] = PLAYER
            return self.reply(out)
        if path == "validate":
            return self.reply(
                None, 204 if body["accessToken"] == TOKEN + "-fresh" else 403
            )
        if path == "refresh":
            if "selectedProfile" in body and body["selectedProfile"] != PLAYER:
                violations.append("wrong profile")
            return self.reply(
                {
                    "accessToken": TOKEN + "-fresh",
                    "clientToken": body["clientToken"],
                    "selectedProfile": ALT if self.server.swap else PLAYER,
                }
            )
        if path == "invalidate":
            return self.reply(None, 204)
        return self.reply(None, 404)

    def do_GET(self):
        u = urlsplit(self.path)
        path = u.path
        calls.append(path)
        if self.headers.get("x-api-key") != (
            "fixture-only" if path.startswith("/v1/") else None
        ):
            violations.append("wrong header scope")
        if path == "/discovery":
            return self.reply(
                {}, headers={"X-Authlib-Injector-API-Location": "/provider"}
            )
        if path == "/provider":
            return self.reply(
                {"meta": {"serverName": "Local"}, "skinDomains": ["localhost"]}
            )
        if path == "/cross":
            return self.reply(
                {},
                headers={
                    "X-Authlib-Injector-API-Location": "https://example.invalid/api"
                },
            )
        if path == "/v1/mods/search":
            q = parse_qs(u.query)
            queries.append(q)
            if q.get("searchFilter") == ["redirect"]:
                return self.reply(None, 302, {"Location": ORIGIN + "/never"})
            if q.get("searchFilter") == ["denied"]:
                return self.reply({"error": KEY}, 403)
            data = [
                project(i)
                for i in FILES
                if str(FILES[i][0]) == q.get("classId", [""])[0]
            ]
            return self.reply({"data": data, "pagination": {"totalCount": len(data)}})
        if path.startswith("/v1/mods/"):
            parts = path.split("/")
            i = int(parts[3])
            if len(parts) == 4:
                return self.reply({"data": project(i)})
            if len(parts) == 5:
                return self.reply(
                    {
                        "data": [artifact(i, n) for n in (101, 102)],
                        "pagination": {"totalCount": 2},
                    }
                )
            return self.reply({"data": artifact(i, int(parts[-1]))})
        if path.startswith("/cdn/"):
            i = int(path.split("/")[2])
            if i == 8:
                return self.reply({"message": KEY}, 403)
            if i == 10:
                return self.reply(b"not a jar")
            return self.reply(FILES.get(i, FILES[1])[2])
        return self.reply(None, 404)


def run(args):
    global ORIGIN, calls, queries, violations
    calls = []
    queries = []
    violations = []
    events = []

    def note(x):
        events.append(x)
        print("PASS", x, flush=True)

    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(
        ("127.0.0.1", 0), Server
    ) as server:
        ORIGIN = f"http://127.0.0.1:{server.server_port}"
        server.swap = False
        threading.Thread(target=server.serve_forever, daemon=True).start()
        root = Path(tmp)
        game = root / "game files"
        setup(game)
        inst = make_version(game)
        env = environment(root)
        env.update(
            HOT_RS_FIXTURE_ORIGIN=ORIGIN,
            MC_LAUNCHER_CF_API_BASE=ORIGIN,
            MC_LAUNCHER_CF_API_KEY=KEY,
            HTTP_PROXY="http://127.0.0.1:1",
            NO_PROXY="",
        )
        binary = str(Path(args.binary).resolve())

        def cmd(*argv):
            return [binary, *argv, "--dir", str(game)]

        def runcli(*argv, ok=True, custom=None):
            r = subprocess.run(
                cmd(*argv),
                env=custom or env,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                timeout=20,
            )
            check_secret(r.stdout + r.stderr)
            assert (r.returncode == 0) == ok, (
                argv,
                r.returncode,
                r.stdout[-500:],
                r.stderr[-500:],
            )
            return r.stdout if ok else r.stderr + r.stdout

        def tui():
            t = Pty(cmd("tui"), env)
            t.expect("Hot-RS")
            t.drain(0.16)
            return t

        def shot(t, start, name):
            if not args.shots:
                return
            from bench_tui import render

            out = Path(args.shots)
            out.mkdir(exist_ok=True, parents=True)
            raw = bytes(t.data[start:])
            check_secret(raw)
            render(raw, *t.size, out / name)

        def quit_tui(t):
            t.send("q")
            t.drain(0.14)
            if t.p.poll() is None:
                t.send("y")
            raw = t.finish()
            check_secret(raw)

        def resume(t, pos):
            t.expect(b"\x1b[?1049h", pos)
            t.drain(0.3)

        def login(t, user, cancel=False):
            t.expect("[y/N] ")
            t.line("y")
            t.expect("Provider username")
            t.line(user)
            t.expect("Esc cancels")
            time.sleep(0.06)
            if cancel:
                return t.send(b"\x1b")
            t.line(PASS)
            if user == "many":
                t.expect("Profile number")
                return t.line("2")

        runcli("offline", "Local")
        runcli("tui", ok=False)
        trial = dict(env, MC_LAUNCHER_CLIENT_ID="11111111-1111-4111-b111-111111111111")
        for option in [[], ["--manual-callback"]]:
            cfg = json.loads(
                runcli("login", "--check", "--json", *option, custom=trial)
            )
            assert cfg["network"] is False and not cfg["registration_verified"]
        runcli(
            "login",
            "--manual-callback",
            "--check",
            "--json",
            ok=False,
            custom=dict(env, MC_LAUNCHER_CLIENT_ID="invalid"),
        )
        note(
            "offline profile, both local Microsoft preflights, invalid client, TUI non-TTY"
        )
        start = cmd("login-yggdrasil", ORIGIN + "/discovery", "-v", ID)
        runcli("login-yggdrasil", ORIGIN + "/provider", "-v", ID, ok=False)
        assert not calls
        with Pty(cmd("login-yggdrasil", ORIGIN + "/cross", "-v", ID), env) as t:
            assert b"changed origin" in t.finish(False)
        with Pty(start, env) as t:
            login(t, "Pixel", True)
            check_secret(t.finish(False))
        assert "authenticate" not in calls
        with Pty(start, env) as t:
            login(t, "bad")
            out = t.finish(False)
            assert b"HTTP 403" in out
            check_secret(out)
        note(
            "external sign-in: non-TTY, cross-origin discovery, Escape, 403 redaction, termios"
        )
        with Pty(start, env) as t:
            login(t, "Pixel")
            out = t.finish()
            assert b"Pixel" in out
            check_secret(out)
        acc = game / "launcher_accounts.json"
        saved = acc.read_bytes()
        check_secret(saved)
        check_secret((game / "launcher_secrets.enc").read_bytes())
        meta = json.loads(runcli("accounts", "--json"))
        slot = "ygg:" + ID
        assert (
            meta["accounts"][slot]["provider"] == ORIGIN + "/provider"
            and meta["default"] != slot
        )
        assert meta["accounts"][meta["default"]]["username"] == "Local"
        runcli("remove-version", "-v", ID, "--yes", ok=False)
        assert inst.is_dir()
        java = root / "mock java"
        java.write_text(
            '#!/bin/sh\n[ -z "$MC_LAUNCHER_CF_API_KEY$CURSEFORGE_API_KEY$HOT_RS_FIXTURE_ORIGIN" ] || exit 98\nif [ "$1" = "-version" ]; then echo \'openjdk version "17.0.4"\' >&2; exit 0; fi\n[ -z "$MC_LAUNCHER_CF_API_KEY$CURSEFORGE_API_KEY$HOT_RS_FIXTURE_ORIGIN" ] || exit 98\nprintf "%s\\n" "$@" > "$HOME/args.txt"\n'
        )
        java.chmod(0o700)
        play = ["play", "--java", str(java)]
        before = len(calls)
        out = runcli(*play, "--dry-run")
        assert b"-javaagent:" in out and b"Pixel" in out and len(calls) == before, out[
            -400:
        ]
        injector = game / ".hot-rs" / "authlib-injector-1.2.8.jar"
        injector.parent.mkdir(exist_ok=True)
        injector.write_bytes(b"tampered")
        assert b"SHA-256 mismatch" in runcli(*play, ok=False) and len(calls) == before
        assert hashlib.sha256(Path(args.injector).read_bytes()).hexdigest() == PIN
        shutil.copy(args.injector, injector)
        runcli("install-injector")
        tamper = json.loads(saved)
        tamper["accounts"][slot]["provider"] = ORIGIN + "/another"
        acc.write_text(json.dumps(tamper))
        runcli(*play, ok=False)
        assert len(calls) == before
        acc.write_bytes(saved)
        note(
            "per-instance secret isolation, refusal to remove, untouched preview, JAR pin and provider tampering"
        )
        server.swap = True
        assert b"different identity" in runcli(*play, ok=False)
        assert not (root / "args.txt").exists() and acc.read_bytes() == saved
        server.swap = False
        runcli(*play)
        actual = (root / "args.txt").read_text().splitlines()
        assert f"-javaagent:{injector}={ORIGIN}/provider" in actual
        encoded = next(
            v for v in actual if v.startswith("-Dauthlibinjector.yggdrasil.prefetched=")
        )
        assert json.loads(base64.b64decode(encoded.split("=", 1)[1]))[
            "skinDomains"
        ] == ["localhost"]
        for tag, value in {
            "--username": "Pixel",
            "--uuid": PLAYER["id"],
            "--userType": "mojang",
            "--accessToken": TOKEN + "-fresh",
        }.items():
            assert actual[actual.index(tag) + 1] == value, tag
        refreshes = calls.count("refresh")
        runcli(*play)
        assert calls.count("refresh") == refreshes
        make_version(game, "second")
        other = runcli(*play, "-v", "second", "--dry-run")
        assert b"Local" in other and b"-javaagent:" not in other
        runcli("logout-yggdrasil", "-v", ID, "--revoke")
        assert calls[-1] == "invalidate"
        note(
            "synthetic Java argv and environment, failed identity switch, refresh rotation, validation, second instance, revocation"
        )
        with tui() as t:
            t.send("5")
            t.drain(0.15)
            t.send("y")
            t.expect("Yggdrasil API")
            pos = t.send(b"\x1b")
            resume(t, pos)
            t.send("y")
            t.expect("Yggdrasil API", pos)
            t.line(ORIGIN + "/discovery")
            pos = login(t, "many")
            resume(t, pos)
            assert b"Pixel" in t.data[pos:]
            shot(t, pos, "bound-account")
            quit_tui(t)
        with tui() as t:
            t.send("5")
            t.drain(0.15)
            t.send("Y")
            t.expect("Unbind ")
            pos = t.line("y")
            resume(t, pos)
            quit_tui(t)
        assert slot not in json.loads(acc.read_text())["accounts"]
        note(
            "TUI y/Y: multi-profile choice, bind, re-enter, unbind and terminal restoration"
        )
        for k in (
            "MC_LAUNCHER_CF_API_BASE",
            "MC_LAUNCHER_CF_API_KEY",
            "HOT_RS_FIXTURE_ORIGIN",
        ):
            assert k not in environment(root)
        runcli("cf-search", "Pixel", ok=False, custom=environment(root))
        runcli(
            "cf-search",
            "Pixel",
            ok=False,
            custom=dict(env, MC_LAUNCHER_CF_API_BASE="https://example.invalid"),
        )
        for q in ["redirect", "denied"]:
            runcli("cf-search", q, ok=False)
        assert "/never" not in calls
        result = json.loads(
            runcli(
                "cf-search",
                "Pixel 你好",
                "-l",
                "fabric",
                "-v",
                ID,
                "--json",
                "--category",
                "12",
                "--page",
                "2",
                "--limit",
                "3",
                "--sort",
                "downloads",
            )
        )
        assert result["results"][0]["project_id"] == 1
        assert all(
            queries[-1][k] == [v]
            for k, v in dict(
                searchFilter="Pixel 你好",
                gameId="432",
                modLoaderType="4",
                gameVersion=ID,
                categoryId="12",
                index="3",
                pageSize="3",
                sortField="6",
            ).items()
        )
        for i, k in enumerate(["mods", "resourcepacks", "shaders", "modpacks"], 1):
            projects = json.loads(
                runcli("cf-search", "--browse", "--cf-kind", k, "--json")
            )
            assert projects["results"][0]["project_id"] == i
        details = json.loads(
            runcli("cf-detail", "1", "--json", "-v", ID, "-l", "fabric")
        )
        assert details["files"][1]["file_id"] == 102 and details["files"][0][
            "required_projects"
        ] == [42]
        note(
            "CurseForge: key origin, 403, redirect refusal, CJK query and filters, 4 classes, detail and dependency IDs"
        )
        (inst / "instance.json").write_text(json.dumps({"loader": "fabric"}))

        def install(i, file="101", ok=True):
            return runcli(
                "cf-detail",
                str(i),
                "-v",
                ID,
                "--install",
                "--mod-version",
                file,
                "--json",
                "--yes",
                "--name",
                "NewPack",
                ok=ok,
            )

        for i in (5, 6, 8, 9, 10, 11, 12, 13):
            before = len(calls)
            out = install(i, ok=False)
            if i in (5, 6, 12):
                assert b"manually" in out
            if i in (5, 6, 11, 12, 13):
                assert not any(p.startswith("/cdn") for p in calls[before:])
            assert not (inst / "mods/mod.jar").exists() and not list(
                (game / "versions").glob(".cf-*")
            )
        note(
            "policy=false, missing URL, denied CDN, bad SHA-1, damaged ZIP, unsafe filename, withheld file, incompatible version"
        )
        for i, folder in [(1, "mods"), (2, "resourcepacks"), (3, "shaderpacks")]:
            output = json.loads(install(i))
            dest = inst / folder / FILES[i][1]
            assert dest.read_bytes() == FILES[i][2] and Path(output["path"]) == dest
            dest.write_bytes(b"old")
            install(i, ok=False)
            assert dest.read_bytes() == b"old"
        pack = json.loads(install(4))
        assert (
            pack["instance"] == "NewPack"
            and (game / "versions" / "NewPack" / "instance.json").is_file()
        )
        note(
            "all 4 authorized install paths, exact file IDs, non-overwrite, imported instance marker"
        )
        with tui() as t:
            t.send("C")
            t.expect("Kind /")
            pos = t.send(b"\x03")
            resume(t, pos)
            cpos = t.send("C")
            t.expect("Kind /", cpos)
            t.line("1")
            t.expect("Search /")
            t.line("Pixel")
            t.expect("Loader (")
            t.line("fabric")
            t.expect("Project ID")
            t.line("1")
            t.expect("File ID")
            t.drain(0.06)
            shot(t, t.data.index(b"CurseForge  /", cpos), "curseforge-choose")
            t.line("102")
            t.expect("Install /")
            pos = t.line("y")
            resume(t, pos)
            quit_tui(t)
        assert (inst / "mods/candidate-102.jar").read_bytes() == FILES[1][2]
        assert not violations, violations
        note(
            "TUI C: search → filters → details → exact version → confirm → install → return; no key or password disclosure"
        )
        server.shutdown()
        print(
            json.dumps(
                {
                    "groups": len(events),
                    "http_requests": len(calls),
                    "real_accounts": False,
                    "real_java": False,
                    "fixture": "loopback-only",
                    "terminal_restored": True,
                }
            )
        )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary")
    p.add_argument("--injector", required=True)
    p.add_argument("--shots")
    run(p.parse_args())
