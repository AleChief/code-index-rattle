#!/usr/bin/env python3
"""Не отвечает ли сервер по прежнему состоянию папки.

    python3 -I rattle/scripts/freshness.py ПРОГРАММА [ВЫГРУЗКА_1С]

ПРОГРАММА - `ci_mcp` или `bsl-indexer`. Проверки на папке, которая создаётся сама, с демоном и без него:

1. один и тот же файл правят 100 раз и сразу спрашивают о новой функции;
2. меняют сразу 100 файлов, как при переключении ветки, и спрашивают сразу, через 0,3 и через 2 секунды;
3. файл меняется десять раз в секунду, а три клиента ищут. Если дана ВЫГРУЗКА_1С (папка с `CommonModules`), то на ней: правится
   один общий модуль, а четвёртый клиент просит граф. Папка копируется, исходная не меняется.

Прежним считается ответ, в котором нет правки, сделанной до вызова. Самая первая правка не считается: в месте, где раньше не
правили, сверка с диском может ещё считаться свежей. Код 0 - прежних ответов нет, граф ответил хотя бы раз.
"""

import importlib.util
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("bench", Path(__file__).with_name("bench.py"))
bench = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(bench)

PROGRAM = os.path.abspath(sys.argv[1]) if len(sys.argv) > 1 else sys.exit(__doc__)
DUMP = Path(sys.argv[2]) if len(sys.argv) > 2 else None
STORM_SECONDS, STORM_RATE = 15, 10
WORK = Path(tempfile.mkdtemp(prefix="freshness-"))
bad = []


def report(name, stale, total, more=""):
    print(f"{name}: прежних ответов {stale} из {total}{more}", flush=True)
    if stale:
        bad.append(name)


class Place:
    """Папка под демоном или без него."""

    def __init__(self, name, folder, has_daemon):
        self.home = WORK / name
        self.home.mkdir()
        self.config = str(self.home / "daemon.toml")
        Path(self.config).write_text(f'[daemon]\nhttp_port = 0\n\n[[paths]]\npath = "{folder}"\nalias = "r"\n')
        self.env = dict(os.environ, CODE_INDEX_HOME=str(self.home), HOME=str(self.home))
        self.daemon = None
        if has_daemon:
            quiet = {"stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL}
            self.daemon = subprocess.Popen([PROGRAM, "daemon", "run"], env=self.env, **quiet)
            while '"ready"' not in self.status():
                time.sleep(0.1)

    def status(self):
        return subprocess.run([PROGRAM, "daemon", "status", "--json"], env=self.env, capture_output=True, text=True).stdout

    def server(self):
        return bench.Server(PROGRAM, self.env, self.config)

    def close(self):
        if self.daemon:
            self.daemon.terminate()
            self.daemon.wait()


def small(name):
    folder = WORK / f"{name}-files"
    folder.mkdir()
    for number in range(100):
        (folder / f"f{number}.py").write_text(f"def first_{number}():\n    pass\n")
    return folder


def misses(server, name):
    return '"body"' not in server.call("get_function", repo="r", name=name)[0]


def quick(name, has_daemon):
    folder = small(name)
    place = Place(name, folder, has_daemon)
    server = place.server()
    misses(server, "first_1")
    time.sleep(1)
    (folder / "f1.py").write_text("def start():\n    pass\n")
    # Первую правку замечает обход папки, а он идёт не при каждом вызове.
    limit = time.time() + 40
    while misses(server, "start"):
        if time.time() > limit:
            report(f"{name}, правка не видна и через 40 секунд", 1, 1)
            server.close()
            place.close()
            return
        time.sleep(0.01)
    stale = 0
    for number in range(100):
        (folder / "f1.py").write_text(f"def next_{number}():\n    pass\n")
        stale += misses(server, f"next_{number}")
    report(f"{name}, правка и сразу вызов", stale, 100)

    stale = total = 0
    for pause in (0, 0.3, 2):
        for turn in range(5):
            # Дольше любого срока, в который сверка считается свежей.
            time.sleep(1)
            for number in range(100):
                (folder / f"f{number}.py").write_text(f"def turn_{int(pause * 10)}_{turn}_{number}():\n    pass\n")
            time.sleep(pause)
            stale += misses(server, f"turn_{int(pause * 10)}_{turn}_99")
            total += 1
    # Фоновая сверка раз в секунду может закончиться прямо перед правкой.
    print(f"{name}, переключение ветки: прежних ответов {stale} из {total}", flush=True)
    if stale > 2:
        bad.append(f"{name}, переключение ветки")
    server.close()
    place.close()


class Storm:
    def __init__(self, place, file, text):
        self.place, self.file, self.text = place, file, text
        self.version = 0
        self.is_over = False
        self.search, self.graph = [], []

    def edit(self):
        base = self.file.read_bytes()
        while not self.is_over:
            fresh = self.file.with_name("storm.tmp~")
            fresh.write_bytes(base + self.text(self.version + 1).encode())
            os.replace(fresh, self.file)
            self.version += 1
            time.sleep(1 / STORM_RATE)

    def look(self):
        server = self.place.server()
        while not self.is_over:
            before, started = self.version, time.time()
            answer, _ = server.call("search_function", repo="r", query="ourstorm")
            seen = max([int(number) for number in re.findall(r"ourstorm_(\d+)", answer)], default=0)
            is_refused = '"indexing"' in answer
            # Первая правка и вызовы до неё не считаются.
            if before > 1:
                self.search.append((seen < before and not is_refused, is_refused, time.time() - started))
            time.sleep(0.02)
        server.close()

    def ask_graph(self):
        server = self.place.server()
        while not self.is_over:
            answer, _ = server.call("get_callers", repo="r", function_name="СообщитьПользователю")
            self.graph.append('"indexing"' not in answer)
            time.sleep(0.02)
        server.close()

    def run(self, name, has_graph):
        # Первый вызов каждого сервера читает индекс.
        self.place.server().close()
        threads = [threading.Thread(target=self.look) for _ in range(3)]
        if has_graph:
            threads.append(threading.Thread(target=self.ask_graph))
        for thread in threads:
            thread.start()
        time.sleep(2)
        editor = threading.Thread(target=self.edit)
        editor.start()
        time.sleep(STORM_SECONDS)
        self.is_over = True
        for thread in [*threads, editor]:
            thread.join()
        stale = sum(is_stale for is_stale, _, _ in self.search)
        refused = sum(is_refused for _, is_refused, _ in self.search)
        longest = max((time for _, _, time in self.search), default=0)
        report(name, stale, len(self.search), f", «идёт индексация» {refused}, самый долгий {longest:.2f} с")
        if has_graph:
            print(f"{name}, граф: ответов {sum(self.graph)} из {len(self.graph)}", flush=True)
        if not self.search or (has_graph and not any(self.graph)):
            bad.append(f"{name}: ответов нет")


def storm():
    folder = small("storm")
    place = Place("storm", folder, True)
    Storm(place, folder / "f7.py", lambda version: f"\ndef ourstorm_{version}():\n    pass\n").run("поток правок", False)
    place.close()
    if DUMP is None:
        return
    folder = WORK / "dump"
    shutil.copytree(DUMP, folder, ignore=shutil.ignore_patterns(".git", ".code-index"))
    module = sorted(folder.glob("CommonModules/*/Ext/Module.bsl"))[0]
    place = Place("storm-1c", folder, True)
    text = "\nПроцедура ourstorm_{0}() Экспорт\nКонецПроцедуры\n".format
    Storm(place, module, text).run("поток правок, 1С", True)
    place.close()


try:
    quick("с демоном", True)
    quick("без демона", False)
    storm()
finally:
    shutil.rmtree(WORK, ignore_errors=True)
print("НЕ ПРОШЛО: " + "; ".join(bad) if bad else "прошло")
sys.exit(1 if bad else 0)
