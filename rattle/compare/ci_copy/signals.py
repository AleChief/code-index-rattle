#!/usr/bin/env python3
"""Прерывание ci_copy сигналом: программа должна убрать за собой.

    signals.py ПОРТ РАБОЧАЯ_ПАПКА [ЧИСЛО_ПРОГОНОВ]

ПОРТ собран компилятором Rattle: в обычном Rust приёма сигналов нет. Сигнал приходит в случайный
момент; после него не остаётся ни файлов, ни ветки, ни записи о рабочем дереве, а чужая запись цела.
"""
import json
import os
import random
import shutil
import signal
import subprocess
import sys
import time

PORT, WORK = [os.path.abspath(p) for p in sys.argv[1:3]]
ROUNDS = int(sys.argv[3]) if len(sys.argv) > 3 else 40
FILES = 6000
SRC, DEST, FOREIGN = WORK + "/source", WORK + "/copy", WORK + "/foreign"
ENV = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
ENV.update(HOME=WORK + "/home", GIT_CONFIG_NOSYSTEM="1", LC_ALL="C")


def git(*args):
    who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"]
    done = subprocess.run(["git", "-C", SRC, *who, *args], env=ENV, capture_output=True, text=True, check=True)
    return done.stdout


def build():
    shutil.rmtree(WORK, ignore_errors=True)
    os.makedirs(WORK + "/home")
    for number in range(FILES):
        folder = f"{SRC}/d{number % 60}"
        os.makedirs(folder, exist_ok=True)
        with open(f"{folder}/f{number}.txt", "w") as out:
            out.write(f"строка {number}\n" * 40)
    git("init", "-q", "-b", "main")
    git("add", "-A")
    git("commit", "-qm", "x")
    git("worktree", "add", "-q", "--detach", FOREIGN)
    git("worktree", "lock", FOREIGN)
    shutil.rmtree(FOREIGN)


def state():
    return git("for-each-ref"), sorted(os.listdir(SRC + "/.git/worktrees")), os.path.lexists(DEST)


def run(args, delay, number, twice):
    child = subprocess.Popen([PORT, SRC, DEST, *args], env=ENV, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    time.sleep(delay)
    child.send_signal(number)
    if twice:
        child.send_signal(number)
    out = child.communicate(timeout=60)[0]
    return child.returncode, out


def clear(args, before):
    shutil.rmtree(DEST, ignore_errors=True)
    if args:
        git("worktree", "prune")
        if "refs/heads/nb" in git("for-each-ref"):
            git("branch", "-D", "nb")
    assert state() == before, state()


def main():
    build()
    before = state()
    tree = ["--worktree", "--branch", "nb"]
    spent = {}
    for args in (tree, []):
        # Первый запуск бывает в разы дольше остальных, поэтому берётся самый быстрый из трёх.
        times = []
        for _ in range(3):
            started = time.time()
            subprocess.run([PORT, SRC, DEST, *args], env=ENV, capture_output=True, check=True)
            times.append(time.time() - started)
            clear(args, before)
        spent[bool(args)] = min(times)
    counts = {}
    for turn in range(ROUNDS):
        random.seed(turn)
        args = random.choice([tree, []])
        number = random.choice([signal.SIGINT, signal.SIGTERM])
        delay = random.uniform(0.02, spent[bool(args)])
        code, out = run(args, delay, number, False)
        where = f"прогон {turn}: {number.name} через {delay:.3f} с, код {code}"
        if code == 0:
            clear(args, before)
        else:
            assert code == 128 + number, where
            assert state() == before, f"{where}: {state()}"
            assert "сигналом" in json.loads(out)["error"]["message"], where
        counts[code] = counts.get(code, 0) + 1
    # Код 0 — копия успела закончиться. Программа, которая не замечает сигналов, давала бы его всегда.
    assert ROUNDS - counts.get(0, 0) >= ROUNDS / 4, counts
    # Второй сигнал — просьба не ждать уборки.
    for part in (2, 4, 8):
        code, _ = run(tree, spent[True] / part, signal.SIGTERM, True)
        if code != 0:
            break
        clear(tree, before)
    assert code == 143, code
    print("коды выхода:", dict(sorted(counts.items())), "время без сигнала:", {k: round(v, 2) for k, v in spent.items()})
    shutil.rmtree(WORK)


main()
