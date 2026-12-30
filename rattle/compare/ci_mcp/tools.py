#!/usr/bin/env python3
"""Сверка ответов инструментов по HTTP: демон и serve порта против демона и serve оригинала.

    python3 rattle/compare/ci_mcp/tools.py РАБОЧАЯ_ПАПКА ОРИГИНАЛ ПОРТ [инструмент...]

РАБОЧАЯ_ПАПКА подготовлена `ci_tools/corpus.py` и `ci_tools/index.py`: в `orig/` лежат
репозитории с базой оригинала. Порт индексирует их копию сам. Вызовы — из `ci_tools/cases.py`.
Не сравниваются номера строк базы, время индексации и размеры сжатого текста."""

import collections
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ci_tools"))
from cases import C, ONE  # noqa: E402
from compare import differences, of_original  # noqa: E402
from mcp_client import Mcp  # noqa: E402
from protocol import free_port  # noqa: E402

LANGUAGES = {"mini": "python", "mix": "python", "onec": "bsl"}


HEAD = "[mcp]\ndedup_enabled = false\n[indexer]\nmax_code_file_size_bytes = 120000\n"


class Side:
    """Демон и по серверу на каждую пару из `configs`: начало `daemon.toml` и папки."""

    def __init__(self, program, work, name, configs):
        self.root = work / name
        self.home = work / f"home-{name}"
        shutil.rmtree(self.home, ignore_errors=True)
        self.home.mkdir()
        self.env = dict(os.environ, CODE_INDEX_HOME=str(self.home), HOME=str(self.home))
        self.program, self.children = program, []
        files = []
        for number, (head, aliases) in enumerate(configs):
            files.append("daemon.toml" if number == 0 else f"serve{number}.toml")
            self.config(files[-1], head, aliases)
        self.start("daemon", "run")
        self.wait_daemon()
        self.ports = []
        for file in files:
            port = free_port()
            self.start("serve", "--transport", "http", "--port", str(port), "--config", str(self.home / file))
            self.ports.append(port)
        self.clients = [self.connect(port) for port in self.ports]

    def config(self, name, text, aliases):
        for alias in aliases:
            text += f'[[paths]]\npath = "{self.root}/{alias}"\nalias = "{alias}"\nlanguage = "{LANGUAGES[alias]}"\n'
        (self.home / name).write_text(text)

    def start(self, *words):
        log = open(self.home / "out.txt", "a")
        self.children.append(subprocess.Popen([self.program, *words], env=self.env, stdout=log, stderr=log))

    def wait_daemon(self):
        for _ in range(1200):
            done = subprocess.run([self.program, "daemon", "status", "--json"], env=self.env, capture_output=True, text=True)
            try:
                paths = json.loads(done.stdout)["paths"]
                if paths and all(path["status"] == "ready" for path in paths):
                    return
            except ValueError:
                pass
            time.sleep(0.1)
        self.stop()
        sys.exit(f"{self.program}: демон не готов")

    def connect(self, port):
        for _ in range(100):
            try:
                return Mcp(port)
            except OSError:
                time.sleep(0.1)
        self.stop()
        sys.exit(f"{self.program}: serve не отвечает")

    def stop(self):
        for child in self.children:
            child.terminate()
            child.wait()


def moved(value, root):
    """Папки у серверов разные."""
    text = json.dumps(value, ensure_ascii=False)
    return json.loads(text.replace(str(root), "$ROOT"))


def copy_for_port(work):
    """Копия репозиториев без базы; возвращает их имена."""
    aliases = sorted(path.name for path in (work / "orig").iterdir())
    shutil.rmtree(work / "port", ignore_errors=True)
    for alias in aliases:
        shutil.copytree(work / "orig" / alias, work / "port" / alias)
        for base in (work / "port" / alias / ".code-index").glob("index.*"):
            base.unlink()
    return aliases


def main():
    work, original, port = Path(sys.argv[1]).resolve(), sys.argv[2], sys.argv[3]
    only = set(sys.argv[4:])
    aliases = copy_for_port(work)
    configs = [(HEAD, aliases), (HEAD, aliases[:1])]
    sides = []
    total, wrong = collections.Counter(), collections.Counter()
    try:
        sides = [Side(original, work, "orig", configs), Side(port, work, "port", configs)]
        for number, cases in enumerate((C, ONE)):
            for tool, args in cases:
                if only and tool not in only:
                    continue
                total[tool] += 1
                left, right = (moved(of_original(side.clients[number], tool, args), side.root) for side in sides)
                found = differences(left, right)
                if found:
                    wrong[tool] += 1
                    print(("все репозитории", "один репозиторий")[number], tool, json.dumps(args, ensure_ascii=False)[:300])
                    for where, was, now in found[:4]:
                        print("   ", where, "\n      оригинал", json.dumps(was, ensure_ascii=False)[:500],
                              "\n      порт    ", json.dumps(now, ensure_ascii=False)[:500])
    finally:
        for side in sides:
            side.stop()
    print(f"{'инструмент':18} сравнений расхождений")
    for tool in sorted(total):
        print(f"{tool:18} {total[tool]:9} {wrong[tool]:12}")
    print(f"{'итого':18} {sum(total.values()):9} {sum(wrong.values()):12}")


if __name__ == "__main__":
    main()
