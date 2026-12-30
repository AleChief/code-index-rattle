#!/usr/bin/env python3
"""Сверка служебного HTTP демона порта с живым оригиналом.

    python3 -I rattle/compare/ci_daemon/compare.py ОРИГИНАЛ ПОРТ РАБОЧАЯ_ПАПКА

ОРИГИНАЛ и ПОРТ — программы code-index и ci_mcp. У каждого демона своя папка состояния и
своя копия одних и тех же проектов. Одни и те же запросы и правки идут обоим.
"""

import http.client
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time


def ordered(text):
    """Папки у оригинала идут в случайном порядке хеш-таблицы."""
    try:
        value = json.loads(text.replace(":$N", ':"$N"'))
    except ValueError:
        return text
    if isinstance(value, dict):
        for key in ("added", "removed", "unchanged", "restarted", "restart_required"):
            if isinstance(value.get(key), list):
                value[key].sort()
        if isinstance(value.get("paths"), list):
            value["paths"].sort(key=lambda row: row["path"])
    return json.dumps(value, ensure_ascii=False)


class Daemon:
    def __init__(self, program, base):
        self.program, self.base = program, base
        self.home = os.path.join(base, "home")
        shutil.rmtree(base, ignore_errors=True)
        os.makedirs(self.home)
        self.process = None

    def path(self, name):
        return os.path.join(self.base, name)

    def write(self, name, text):
        path = self.path(name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as file:
            file.write(text)

    def config(self, text):
        self.write("home/daemon.toml", text.replace("$BASE", self.base))

    def run(self, *words):
        env = dict(os.environ, CODE_INDEX_HOME=self.home)
        done = subprocess.run([self.program, *words], env=env, capture_output=True, text=True, timeout=60)
        out = self.clean(done.stdout)
        # `ordered` для текста: строки «- [состояние] папка».
        rows = sorted(line for line in out.splitlines() if line.startswith("    - ["))
        text = "\n".join(rows.pop(0) if line.startswith("    - [") else line for line in out.splitlines())
        # Порядок папок у оригинала случаен. Отступы печати сверяются отдельно: их теряет `ordered`.
        lines = sorted(line.rstrip(",") for line in text.splitlines()) if text.startswith("{") else []
        out = "\n".join([ordered(text.replace(": $N", ': "$N"')), *lines])
        return done.returncode, out, self.clean(done.stderr)

    def start(self):
        env = dict(os.environ, CODE_INDEX_HOME=self.home)
        out = open(self.path("out.txt"), "a")
        self.process = subprocess.Popen([self.program, "daemon", "run"], env=env, stdout=out, stderr=out)
        deadline = time.time() + 60
        while time.time() < deadline:
            try:
                info = json.load(open(self.path("home/daemon.json")))
                if info["pid"] == self.process.pid:
                    self.port = info["http_port"]
                    self.info = info
                    return
            except (OSError, ValueError):
                pass
            time.sleep(0.05)
        raise SystemExit(f"{self.program}: демон не запустился")

    def ask(self, method, target, headers=None, body=None):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60)
        try:
            connection.request(method, target.replace("$BASE", self.base), body=body, headers=headers or {})
            answer = connection.getresponse()
            data = answer.read().decode("utf-8", "replace")
            named = {k.lower(): v for k, v in answer.getheaders()}
            kept = {k: named[k] for k in ("content-type", "allow") if k in named}
            return answer.status, kept, ordered(self.clean(data))
        except (OSError, http.client.HTTPException) as error:
            return type(error).__name__, {}, ""
        finally:
            connection.close()

    def clean(self, text):
        """Убирает то, что у двух запусков одинаковым быть не может."""
        text = text.replace(self.base, "$BASE")
        text = re.sub(r"\d{4}-\d\d-\d\dT[0-9:.]+(\+00:00|Z)", "$TIME", text)
        text = re.sub(r"\d{4}-\d\d-\d\d \d\d:\d\d:\d\d( ?[+-]\d\d:?\d\d)?", "$TIME", text)
        text = re.sub(r'"(pid|uptime_sec|http_port)":( ?)\d+', r'"\1":\2$N', text)
        text = re.sub(r"127\.0\.0\.1:\d+", "127.0.0.1:$N", text)
        text = re.sub(r"PID:? *\d+", "PID $N", text)
        if not text.startswith("{"):
            text = re.sub(r"(?i)(uptime|работает)[^\n]*", r"\1 $N", text)
        return text

    def wait_ready(self, timeout=60):
        deadline = time.time() + timeout
        while time.time() < deadline:
            status, _, text = self.ask("GET", "/health")
            if status == 200:
                paths = json.loads(text)["paths"]
                if all(p["status"] in ("ready", "error") for p in paths):
                    return
            time.sleep(0.05)

    def stop(self):
        if self.process and self.process.poll() is None:
            self.process.send_signal(signal.SIGTERM)
            try:
                self.process.wait(20)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()


class Report:
    def __init__(self):
        self.same = 0
        self.different = []

    def check(self, name, left, right):
        if left == right:
            self.same += 1
        else:
            self.different.append(name)
            print(f"РАЗНИЦА {name}\n  оригинал: {left}\n  порт:     {right}")


REQUESTS = [
    ("GET", "/health"), ("HEAD", "/health"), ("POST", "/health"), ("DELETE", "/health"),
    ("GET", "/update-status"), ("POST", "/update-status"),
    ("GET", "/path-status"), ("GET", "/path-status?path="),
    ("GET", "/path-status?path=$BASE/a"), ("GET", "/path-status?path=$BASE/a/"),
    ("GET", "/path-status?path=$BASE/b"), ("GET", "/path-status?path=$BASE/none"),
    ("GET", "/path-status?path=$BASE/b/../a"), ("GET", "/path-status?path=%2Fnowhere"),
    ("GET", "/path-status?path=relative"), ("GET", "/path-status?other=1"),
    ("GET", "/path-status?path=$BASE/a&path=$BASE/b"), ("GET", "/path-status?path=$BASE/a&x=1"),
    ("GET", "/path-status?path=%D0%BF%D0%B0%D0%BF%D0%BA%D0%B0"), ("GET", "/path-status?path=%zz"),
    ("GET", "/path-status?path=a+b"), ("POST", "/path-status?path=$BASE/a"),
    ("GET", "/reload"), ("GET", "/stop"), ("PUT", "/reload"),
    ("GET", "/"), ("GET", "/nothing"), ("POST", "/nothing"), ("GET", "/health/"), ("GET", "/health?x=1"),
    ("POST", "/reload"),
]

FILES = {
    "a/a.py": "def foo():\n    return bar()\n\n\ndef bar():\n    return 1\n",
    "a/notes.md": "# notes\n",
    "b/m.rs": "fn main() {}\n",
    "c/x.go": "package main\n\nfunc main() {}\n",
}

TWO = '[[paths]]\npath = "$BASE/a"\nalias = "a"\nlanguage = "python"\n\n[[paths]]\npath = "$BASE/b"\nalias = "b"\nlanguage = "rust"\n'
THIRD = '\n[[paths]]\npath = "$BASE/c"\nalias = "c"\nlanguage = "go"\n'

CONFIGS = [
    ("добавлена папка", TWO + THIRD),
    ("та же настройка", TWO + THIRD),
    ("папка убрана", TWO),
    ("другой debounce", TWO.replace('alias = "a"\n', 'alias = "a"\ndebounce_ms = 700\n')),
    ("другой размер кода", TWO.replace('alias = "a"\n', 'alias = "a"\nmax_code_file_size_bytes = 5000\n')),
    ("другой язык", TWO.replace('"rust"', '"python"')),
    ("настройки демона", '[daemon]\nlog_level = "debug"\n\n' + TWO),
    ("другой порт", "[daemon]\nhttp_port = 45999\n\n" + TWO),
    ("битый файл", "[[paths]\npath = 1\n"),
    ("неверный тип", "[[paths]]\npath = 1\n"),
    ("папки нет", TWO + '\n[[paths]]\npath = "$BASE/none"\nalias = "n"\nlanguage = "python"\n'),
    ("два одинаковых алиаса", TWO + '\n[[paths]]\npath = "$BASE/c"\nalias = "a"\nlanguage = "go"\n'),
    ("пусто", ""),
    ("снова две", TWO),
]


def both(daemons, action):
    return [action(daemon) for daemon in daemons]


def main():
    original, port, work = sys.argv[1:4]
    report = Report()
    daemons = [Daemon(original, os.path.join(work, "original")), Daemon(port, os.path.join(work, "port"))]
    try:
        for words in (["daemon", "status"], ["daemon", "status", "--json"], ["daemon", "reload"], ["daemon", "stop"]):
            report.check("без демона: " + " ".join(words), *both(daemons, lambda d: d.run(*words)))
        for daemon in daemons:
            for name, text in FILES.items():
                daemon.write(name, text)
            daemon.config(TWO)
            daemon.start()
            daemon.wait_ready()
        report.check("ключи daemon.json", *both(daemons, lambda d: sorted(d.info)))
        for method, target in REQUESTS:
            report.check(f"{method} {target}", *both(daemons, lambda d: d.ask(method, target)))
        for words in (["daemon", "status"], ["daemon", "status", "--json"], ["daemon", "reload"]):
            report.check(" ".join(words), *both(daemons, lambda d: d.run(*words)))
        second = both(daemons, lambda d: d.run("daemon", "run"))
        report.check("второй демон: код", *[answer[0] for answer in second])
        print("второй демон:", [answer[2].strip().splitlines()[-1:] for answer in second])
        for name, text in CONFIGS:
            for daemon in daemons:
                daemon.config(text)
            time.sleep(1.5)  # оба замечают правку сами
            both(daemons, lambda d: d.wait_ready())
            report.check(f"{name}: reload", *both(daemons, lambda d: d.ask("POST", "/reload")))
            both(daemons, lambda d: d.wait_ready())
            report.check(f"{name}: health", *both(daemons, lambda d: d.ask("GET", "/health")))
        report.check("daemon stop", *both(daemons, lambda d: d.run("daemon", "stop")))
        for daemon in daemons:
            daemon.process.wait(40)
        report.check("код выхода", *[d.process.returncode for d in daemons])
        left = [sorted(n for n in os.listdir(d.home) if n.startswith("daemon.")) for d in daemons]
        report.check("что осталось в папке", *left)
    finally:
        both(daemons, lambda d: d.stop())
    print(f"совпало {report.same}, различий {len(report.different)}: {report.different}")


if __name__ == "__main__":
    main()
