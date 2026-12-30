"""Инструменты на повреждённом репозитории: порт против сервера оригинала.

    python3 damage.py code-index probe ПАПКА_golden.py СЕМЯ ЧИСЛО

Каждый шаг портит один файл в копии репозитория `main` из эталона, задаёт одни и те же
вопросы и возвращает файл на место. Отдельно считаются ошибки с разным текстом git и
случаи, когда git отказал, а порт ответил: он читает меньше объектов. Такой ответ сверяется
с ответом на том же репозитории без повреждений.
"""
import json
import os
import random
import re
import shutil
import subprocess
import sys
from pathlib import Path

import cases
from mcp import Server


NOW = re.compile(r'("resolved_at":"[^"]*?)\d\d:\d\d:\d\d([-+][\d:]+")')


def main():
    original, probe = (str(Path(p).resolve()) for p in sys.argv[1:3])
    work, seed, count = Path(sys.argv[3]).resolve(), int(sys.argv[4]), int(sys.argv[5])
    rnd = random.Random(seed)
    root = work / f"damaged-{seed}"
    shutil.copytree(work / "unpacked", root)
    home = work / f"home-{seed}"
    home.mkdir()
    (home / "daemon.toml").write_text(f'[[paths]]\npath = "{root}/main"\nalias = "main"\ngit = true\n')
    subprocess.run([original, "index", str(root / "main"), "--force"], env=dict(cases.ENV, CODE_INDEX_HOME=str(home)), capture_output=True, check=True)
    facts = cases.Facts("main", str(root / "main"))
    maker = cases.Cases([facts], rnd)
    git = root / "main/.git"
    files = [p for p in git.rglob("*") if p.is_file() and "logs" not in p.parts and "worktrees" not in p.parts and p.suffix != ".rev"]
    weights = [len(files) // 4 if p.suffix in (".pack", ".idx") else 1 for p in files]
    server = Server([original, "serve", "--config", str(home / "daemon.toml")], str(home), {"TZ": "UTC"})
    port = subprocess.Popen([probe, "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=dict(cases.ENV, TZ="UTC"))
    same = both_fail = tolerant = wrong = other = 0

    def ask(tool, args):
        port.stdin.write(json.dumps({"root": str(root / "main"), "git_path": None, "alias": "main", "tool": tool, "args": args, "language": ""}).encode() + b"\n")
        port.stdin.flush()
        line = port.stdout.readline()
        if not line:
            sys.exit(f"порт упал: {tool} {args}")
        return NOW.sub(r"\1…\2", json.loads(line)["text"])

    for step in range(count):
        path = rnd.choices(files, weights)[0]
        good = path.read_bytes()
        bad = bytearray(good)
        how = rnd.choice(["бит", "бит", "бит", "байт", "обрыв", "хвост", "нет", "пусто"])
        if how == "бит" and bad:
            bad[rnd.randrange(len(bad))] ^= 1 << rnd.randrange(8)
        elif how == "байт" and bad:
            bad[rnd.randrange(len(bad))] = rnd.choice([0, 0xff, 0x80, 0x0a])
        elif how == "обрыв" and bad:
            del bad[rnd.randrange(len(bad)):]
        elif how == "хвост":
            bad += bytes(rnd.randrange(256) for _ in range(30))
        path.chmod(0o644)
        path.write_bytes(b"" if how == "пусто" else bad)
        if how == "нет":
            path.unlink()
        later = []
        for tool in rnd.sample(cases.TOOLS, 3):
            args = maker.make(tool)
            reply = server.call(tool, args)
            if "error" in reply or args.get("repo") != "main":
                continue
            want = reply["result"]["content"][0]["text"]
            want, got = (cases.without_page_call(text) for text in (NOW.sub(r"\1…\2", want), ask(tool, args)))
            if want == got:
                same += 1
                continue
            failed = ['"error":' in text[:40] or '"error":"git' in text for text in (want, got)]
            if all(failed):
                both_fail += 1
                continue
            if failed[0]:
                tolerant += 1
                later.append((how, tool, args, got))
                continue
            other += 1
            print("РАЗНИЦА", how, path.relative_to(git), tool, json.dumps(args, ensure_ascii=False)[:300])
            at = next((i for i, (x, y) in enumerate(zip(want, got)) if x != y), min(len(want), len(got)))
            print("  ориг:", want[max(0, at - 80):at + 300])
            print("  порт:", got[max(0, at - 80):at + 300])
        path.write_bytes(good)
        for how, tool, args, got in later:
            if cases.without_page_call(ask(tool, args)) != got:
                wrong += 1
                print("НЕВЕРНЫЙ ОТВЕТ", how, path.relative_to(git), tool, json.dumps(args, ensure_ascii=False)[:300])
                print("  порт:", got[:600])
    server.close()
    port.stdin.close()
    shutil.rmtree(root)
    shutil.rmtree(home)
    print(f"семя {seed}: шагов {count}, ответов одинаково {same}, обе ошибки с разным текстом {both_fail}, "
          f"git отказал, порт ответил {tolerant} (из них неверно {wrong}), прочих расхождений {other}")


main()
