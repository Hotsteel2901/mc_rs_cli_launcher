"""Exercise the real action desk and a local-only OAuth refusal in a PTY."""
import re
import sys
import tempfile
import urllib.parse
import http.client
from pathlib import Path
from qa_pty import Pty, environment, setup, make_version
from bench_tui import quit

def run(binary):
    with tempfile.TemporaryDirectory() as path:
        home = Path(path)
        game = home / "测试 workspace"
        setup(game)
        make_version(game)
        make_version(game, "1.20.1")
        env = environment(home)
        cmd = [str(Path(binary).resolve()), "--dir", str(game)]
        with Pty(cmd + ["tui", "--lang", "en"], env, 120, 32) as t:
            t.expect("LIBRARY")
            t.send("\x1b[B")
            t.drain(.25)
            assert "1.20.1" in (game / "launcher_tui.json").read_text()
            t.send("\x1bOQ")
            t.expect("ACTIONS")
            t.send("list-installed\r")
            t.expect("unset")
            t.send("--json\r")
            t.drain(.2)
            t.send("\x1b[21~")
            t.expect("Esc edit")
            pos = t.send("\x1b[21~")
            t.expect("Enter to return", pos)
            assert b"1.20.1" in t.data[pos:] and b"1.21.4" in t.data[pos:]
            pos = t.send("\r")
            t.expect("LIBRARY", pos)
            quit(t)
        print("PASS F2 · instance switch, option filter, review, local execution and return")
        with Pty(cmd + ["tui", "--lang", "en"], env, 86, 23) as t:
            import pyte

            def view(keys):
                t.send(keys)
                t.drain(.32)
                screen = pyte.Screen(*t.size)
                pyte.ByteStream(screen).feed(bytes(t.data))
                return "\n".join(screen.display)

            t.expect("Hot-RS")
            assert "COMMON" in view("\x1bOQplay\r")
            assert "OPTIONS" in view("\x1bOR")
            assert "COMMON" in view("\x1bOR")
            assert "1.21.4" in view("\r1.2")
            assert "1.20.1" in view("\t\t\r")
            assert "fabric" in view("loader\rf\t\r")
            review = view("\x1b[21~")
            assert "REVIEW" in review and "1.20.1" in review and "fabric" in review, review
            view("\x1b")
            view("\x1b")
            assert "powershell" in view("completions\r\r")
            view("invalid-shell\r")
            view("\x1b[21~")
            pos = t.send("\x1b[21~")
            t.expect("Enter to return", pos)
            result = view("\r")
            assert "Command failed" in result and "invalid-shell" in result, result
            view("\x1b")
            view("\x1b")
            quit(t)
        print("PASS F3 · filtered instance and loader values, review, failed command retains edits")
        env.update(BROWSER="/bin/true", MC_LAUNCHER_CLIENT_ID="10000000-0203-4531-9012-300000000012")
        with Pty(cmd + ["login"], env) as t:
            t.expect("Waiting for browser")
            url = re.search(rb"https://login.microsoftonline.com/[^\s]+", t.data)[0].decode()
            q = urllib.parse.parse_qs(urllib.parse.urlsplit(url).query)
            assert q["code_challenge_method"] == ["S256"]
            cb = urllib.parse.urlsplit(q["redirect_uri"][0])
            assert cb.hostname == "localhost" and cb.port
            for state in ["wrong", q["state"][0]]:
                conn = http.client.HTTPConnection("127.0.0.1", cb.port, timeout=3)
                conn.request("GET", "/?error=access_denied&state=" + state, headers={"Host": cb.netloc})
                response = conn.getresponse()
                assert response.status == 400 and state.encode() not in response.read()
                conn.close()
            assert b"Authorization refused" in t.finish(False)
        print("PASS browser · PKCE, loopback, ignored foreign state, refusal and cleanup")

if __name__ == "__main__":
    run(sys.argv[1])
