"""Готовит репозитории и ДОМ для `tools.py`.

    python3 repos.py ОРИГИНАЛ НОВАЯ_ПАПКА [ЧУЖОЙ_РЕПОЗИТОРИЙ...]
    python3 repos.py --1c bsl-indexer НОВАЯ_ПАПКА [sortdir.so]

Первый вид: рабочее дерево, bare, worktree, обрезанная и пустая история, вложенные папки,
`git_path` мимо корня и испорченный репозиторий; из чужих берутся копии. Второй — мини-база
1С из приёмки с длинной случайной историей; `sortdir.so` (см. `ci_bsl_meta/sortdir.c`)
закрепляет порядок файлов, от которого у оригинала зависит порядок обхода.
"""
import json
import os
import subprocess
import sys
from pathlib import Path

import cases

HERE = Path(__file__).resolve().parent


def run(*args, **env):
    subprocess.run([str(a) for a in args], env=dict(cases.ENV, **env), check=True, stdout=subprocess.DEVNULL)


def write_home(original, home, repos, extra="", **env):
    home.mkdir(parents=True)
    config = "[daemon]\nhttp_port = 0\n\n"
    for alias, root, path in repos:
        config += f'[[paths]]\npath = "{root}"\nalias = "{alias}"\ngit = true\n{extra}' + (f'git_path = "{path}"\n' if path else "") + "\n"
    (home / "daemon.toml").write_text(config)
    (home / "repos.json").write_text(json.dumps([[a, str(r), str(p) if p else None] for a, r, p in repos]))
    # Без `--force` оригинал дописывает в каждый ответ замечание о старом индексе.
    for root in dict.fromkeys(str(r[1]) for r in repos):
        run(original, "index", root, "--force", CODE_INDEX_HOME=str(home), **env)


def common(original, work, foreign):
    repos = work / "repos"
    repos.mkdir(parents=True)
    for number in (1, 2):
        run(sys.executable, HERE / "synth.py", repos / f"s{number}", number, 400)
    run("git", "clone", "-q", "--bare", repos / "s1", repos / "s1.git")
    run("git", "clone", "-q", "--depth", "3", f"file://{repos}/s2", repos / "shallow")
    run("git", "-C", repos / "s2", "worktree", "add", "-q", "--detach", repos / "tree", "HEAD~5")
    run("git", "init", "-q", repos / "empty")
    for name in ("plain", "broken"):
        (repos / name).mkdir()
    (repos / "broken/.git").write_text("gitdir: missing-git-directory\n")
    out = [("s1", repos / "s1", None), ("s1b", repos / "plain", repos / "s1.git"), ("s1sub", repos / "s1/src", None), ("s2", repos / "s2", None),
           ("tree", repos / "tree", None), ("shallow", repos / "shallow", None), ("empty", repos / "empty", None), ("plain", repos / "plain", None),
           ("broken", repos / "broken", None), ("outside", repos / "plain", repos / "s2"), ("missing", repos / "plain", repos / "nowhere"),
           ("ingit", repos / "s1/.git", None), ("viagit", repos / "s1", repos / "s1/.git")]
    for path in foreign:
        name = Path(path).resolve().name
        run("git", "clone", "-q", "--no-hardlinks", path, repos / name)
        out.append((name, repos / name, None))
    write_home(original, work / "home", out)


def onec(original, work, sortdir):
    out = []
    for number in (4, 7):
        base = work / f"mini{number}"
        run(sys.executable, HERE.parents[1] / "scripts/acceptance.py", "--prepare-only", "--workspace", base)
        run(sys.executable, HERE / "synth_1c.py", base / "repo", number, 80)
        out.append((f"mini{number}", base / "repo", None))
    env = {"LD_PRELOAD": sortdir} if sortdir else {}
    write_home(original, work / "home", out, 'language = "bsl"\n', **env)


def main():
    args = sys.argv[1:]
    if args[0] == "--1c":
        onec(Path(args[1]).resolve(), Path(args[2]).resolve(), args[3] if len(args) > 3 else None)
    else:
        common(Path(args[0]).resolve(), Path(args[1]).resolve(), args[2:])


main()
