#!/usr/bin/env python3
"""Сверка командной строки ci_copy с code-index-copy: код, отчёт, текст ошибки или справки.

    cli.py ОРИГИНАЛ ПОРТ РАБОЧАЯ_ПАПКА [СЛУЧАЙНЫХ]

Имя программы и версия у порта свои, поэтому при сравнении заменяются.
"""
import json
import os
import random
import re
import subprocess
import sys

ORIGINAL, PORT, WORK = [os.path.abspath(p) for p in sys.argv[1:4]]
COUNT = int(sys.argv[4]) if len(sys.argv) > 4 else 2000
WORDS = """a b --worktree --branch --branch=x --branch= --commit --commit=y --index-home --index-home=h --port --port=1
--port=0 --port=65536 --port=-1 --port=x --port= 80 --alias --alias=al --language --language=py -h --help -V --version
-- - -x -hV -Vh -wh --help=1 --version=1 --worktree=1 --brunch --branches --indexhome --prt --aliass --lang --work --com
--no-worktree HEAD c --index-home=/ --alias=б --language= '' help --PORT --port=+5 --port=007 -b --- --=x --x=y
--worktre --worktree --helpp --versio -h=1 -p 1""".split()
FIXED = [
    [], ["a"], ["a", "b", "c"], ["--help"], ["-h"], ["--version"], ["-V"], ["a", "b", "--branch", "x"],
    ["a", "b", "--worktree"], ["a", "b", "--commit", "x"], ["a", "b", "--worktree", "--branch", "x", "--commit"],
    ["a", "b", "--port", "1"], ["a", "b", "--index-home", "h"], ["a", "b", "--index-home", "h", "--port", "1"],
    ["a", "b", "--alias", "q"], ["a", "b", "--language", "py"], ["--", "a", "b"], ["--", "--worktree", "b"],
    ["a", "b", "--index-home", "h", "--port", "1", "--alias", "плохой алиас"],
    ["a", "b", "--index-home", "h", "--port", "1", "--alias", "a", "--language", "p/y"],
    ["a", "b", "--worktree", "--worktree"], ["a", "b", "--port=1", "--port=2"], ["", "b"], ["a", ""],
    ["a", "b", "--index-home", "", "--port", "1", "--alias", "a"], ["a\nb", "c", "--x\ny"], ["a", "b", "--port", "1\n2"],
]


def call(program, args):
    env = dict(os.environ, HOME=WORK, GIT_CEILING_DIRECTORIES="/")
    done = subprocess.run([program, *args], cwd=WORK, env=env, capture_output=True, timeout=20)
    texts = []
    for text in (done.stdout.decode(), done.stderr.decode()):
        text = text.replace("code-index-copy", "ПРОГРАММА").replace("ci_copy", "ПРОГРАММА")
        texts.append(text)
    if texts[0].startswith("{"):
        report = json.loads(texts[0])
        report.pop("timings_ms", None)
        report.pop("fts_optimized", None)
        texts[0] = json.dumps(report, ensure_ascii=False)
    else:
        texts[0] = re.sub(r"ПРОГРАММА \d.*", "ПРОГРАММА ВЕРСИЯ", texts[0])
    return done.returncode, *texts


def main():
    os.makedirs(WORK, exist_ok=True)
    rnd = random.Random(7)
    calls = list(FIXED)
    for _ in range(COUNT):
        calls.append([("" if w == "''" else w) for w in rnd.choices(WORDS, k=rnd.randrange(1, 9))])
    bad = 0
    for args in calls:
        left, right = call(ORIGINAL, args), call(PORT, args)
        if left != right:
            bad += 1
            if bad <= 25:
                print(f"! {args}")
                for name, a, b in zip(("код", "stdout", "stderr"), left, right):
                    if a != b and not (name == "stdout" and left[2] != right[2]):
                        print(f"  {name}\n    оригинал: {a!r}\n    порт:     {b!r}")
    print(f"вызовов {len(calls)}, с расхождениями {bad}")


main()
