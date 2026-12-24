"""Run the installed shell completion hooks against an isolated instance on Linux."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from qa_pty import Pty, environment, make_version


def run(binary):
    exe = Path(binary).resolve()
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        game = home / "Game Root"
        make_version(game, "红石 World")
        env = environment(home)
        env.update(PATH=str(exe.parent) + os.pathsep + os.environ["PATH"], GAME=str(game))
        checks = {
            "bash": r"""
                source "$HOOK"
                COMP_WORDS=(hot-rs-launcher play --dir "$GAME" -v 红)
                COMP_CWORD=5
                _hot_rs_launcher
                printf '%s\n' "${COMPREPLY[@]}"
            """,
            "zsh": r"""
                autoload -Uz compinit
                compinit -D
                source "$HOOK"
                words=(hot-rs-launcher play --dir "$GAME" -v 红)
                CURRENT=6
                PREFIX=红
                compadd() { print -rl -- "$@" }
                _hot_rs_launcher
            """,
            "fish": r"""
                source "$HOOK"
                complete -C "hot-rs-launcher play --dir '$GAME' -v 红"
                complete -C "hot-rs-launcher completions "
            """,
            "pwsh": r"""
                . $env:HOOK
                $line = "hot-rs-launcher play --dir '$env:GAME' -v 红"
                (TabExpansion2 $line $line.Length).CompletionMatches.CompletionText
            """,
            "elvish": """
                $edit:completion:arg-completer[hot-rs-launcher] hot-rs-launcher play --dir $E:GAME -v 红
            """,
        }
        for shell, check in checks.items():
            if not shutil.which(shell):
                print("SKIP", shell)
                continue
            hook = home / (shell + ".ps1")
            hook.write_bytes(subprocess.check_output([exe, "completions", shell], env=env))
            env["HOOK"] = str(hook)
            if shell == "elvish":
                with hook.open("a") as out:
                    out.write(check)
                with Pty([shell, "-rc", str(hook)], env, 100, 24) as t:
                    t.expect("红石 World")
            else:
                flags = {"bash": ["--norc"], "zsh": ["-f"], "pwsh": ["-NoProfile"], "fish": ["--no-config"]}
                result = subprocess.run([shell, *flags[shell], "-c", check], env=env,
                                        capture_output=True, text=True, timeout=15)
                assert result.returncode == 0 and "红石 World" in result.stdout, result
                if shell == "fish":
                    assert "powershell" in result.stdout, result
            print("PASS", shell, flush=True)


if __name__ == "__main__":
    run(sys.argv[1])
