#!/usr/bin/env python3
"""Сбои под демоном порта: после каждого индекс сходится с файлами на диске. Код 0 или 1.

    python3 -I faults.py ПРОГРАММА [ОБРАЗ]

- файл индекса обрезан или испорчен, пока демон стоял: после запуска индекс строится заново и сходится;
- демон убит `kill -9` посреди записи индекса (20 раз в случайный момент после правок): после запуска сходится;
- папку репозитория убрали и вернули под живым демоном: состояние не `ready`, пока её нет, после возврата сходится;
- место на диске кончилось (нужен ОБРАЗ, например bsl-indexer:local: индексы на маленьком tmpfs в контейнере):
  пока места нет, демон жив, а ответ - прежняя находка или явная ошибка «нет места», не пустой список; когда место
  освободили, правки видны.

«Сходится» значит: число файлов и функций в `get_stats` равно тому, что лежит на диске, а `search_function` находит
последнюю записанную версию каждой проверяемой функции и не находит удалённую."""
import json, os, random, shutil, signal, subprocess, sys, tempfile, time

PROGRAM = os.path.abspath(sys.argv[1])
IMAGE = sys.argv[2] if len(sys.argv) > 2 else None
WORK = tempfile.mkdtemp(prefix="faults")
REPO = os.path.join(WORK, "repo")
FILES, FUNCTIONS = 3000, 12
failed = []


def say(ok, text):
    print(("прошло: " if ok else "НЕ ПРОШЛО: ") + text, flush=True)
    if not ok:
        failed.append(text)


def write(i, version):
    """Файл i: FUNCTIONS функций с версией в имени первой."""
    body = [f"def file_{i}_v{version}():\n    return {version}\n"]
    body += [f"def file_{i}_part_{k}(value):\n    return value + {k}\n" for k in range(1, FUNCTIONS)]
    path = os.path.join(REPO, f"pkg_{i % 30}", f"mod_{i}.py")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path + ".tmp", "w") as f:
        f.write("\n\n".join(body))
    os.replace(path + ".tmp", path)


class Side:
    """Демон и сервер порта на хосте."""

    def __init__(self):
        self.home = os.path.join(WORK, "home")
        os.makedirs(self.home, exist_ok=True)
        self.config = os.path.join(self.home, "daemon.toml")
        with open(self.config, "w") as f:
            f.write(f'[daemon]\nhttp_port = 0\n[mcp]\ndedup_enabled = false\n[[paths]]\npath = "{REPO}"\nalias = "r"\n'
                    'language = "python"\n')
        self.env = dict(os.environ, CODE_INDEX_HOME=self.home, HOME=self.home)
        self.env.pop("CODE_INDEX_DATA_DIR", None)
        self.daemon = None

    def start(self):
        log = open(os.path.join(self.home, "daemon.out"), "a")
        self.daemon = subprocess.Popen([PROGRAM, "daemon", "run"], env=self.env, stdout=log, stderr=log)

    def status(self):
        out = subprocess.run([PROGRAM, "daemon", "status", "--json"], env=self.env, capture_output=True, text=True).stdout
        try:
            return [p.get("status") for p in json.loads(out).get("paths", [])]
        except json.JSONDecodeError:
            return []

    def wait_ready(self, seconds=300):
        end = time.time() + seconds
        while time.time() < end:
            if self.status() == ["ready"]:
                return True
            if self.daemon.poll() is not None:
                return False
            time.sleep(0.1)
        return False

    def stop(self, hard=False):
        if self.daemon and self.daemon.poll() is None:
            self.daemon.send_signal(signal.SIGKILL if hard else signal.SIGTERM)
            self.daemon.wait(30)

    def ask(self, calls):
        """Ответы `serve --transport stdio` на список вызовов (инструмент, аргументы)."""
        proc = subprocess.Popen([PROGRAM, "serve", "--transport", "stdio", "--config", self.config],
                                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=self.env,
                                text=True)
        lines = [{"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "faults", "version": "0"}}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"}]
        lines += [{"jsonrpc": "2.0", "id": n + 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}
                  for n, (tool, args) in enumerate(calls)]
        out, _ = proc.communicate("".join(json.dumps(line) + "\n" for line in lines), timeout=120)
        answers = {}
        for line in out.splitlines():
            message = json.loads(line)
            if message.get("id"):
                answers[message["id"]] = message
        return [answers.get(n + 1) for n in range(len(calls))]


def agrees(side, versions, removed):
    """Индекс сходится с диском: числа и проверяемые функции."""
    rnd = random.Random(len(removed) + sum(versions.values()))
    probe = rnd.sample(sorted(versions), 15)
    calls = [("get_stats", {"repo": "r"})]
    calls += [("search_function", {"repo": "r", "query": f"file_{i}_v{versions[i]}"}) for i in probe]
    calls += [("search_function", {"repo": "r", "query": name}) for name in sorted(removed)[-5:]]
    answers = side.ask(calls)
    if any(a is None or "result" not in a or a["result"].get("isError") for a in answers):
        return "нет ответа или ошибка: " + str([a for a in answers if a is None or "result" not in a][:1])[:300]
    texts = [a["result"]["content"][0]["text"] for a in answers]
    db = json.loads(texts[0]).get("db", {})
    if db.get("total_files") != len(versions) or db.get("total_functions") != len(versions) * FUNCTIONS:
        return f"в индексе {db.get('total_files')} файлов и {db.get('total_functions')} функций, на диске {len(versions)} и " \
               f"{len(versions) * FUNCTIONS}"
    for i, text in zip(probe, texts[1:16]):
        if f'"name":"file_{i}_v{versions[i]}"' not in text:
            return f"нет file_{i}_v{versions[i]}"
    for name, text in zip(sorted(removed)[-5:], texts[16:]):
        if f'"name":"{name}"' in text:
            return f"удалённая {name} всё ещё в индексе"
    return None


def edit(versions, removed, rnd, count):
    for i in rnd.sample(sorted(versions), count):
        removed.add(f"file_{i}_v{versions[i]}")
        versions[i] += 1
        write(i, versions[i])


def index_file():
    return os.path.join(REPO, ".code-index", "index.rattle")


def main():
    rnd = random.Random(5)
    versions = {i: 0 for i in range(FILES)}
    removed = set()
    for i in versions:
        write(i, 0)
    side = Side()
    side.start()
    say(side.wait_ready(), "индекс построен")
    problem = agrees(side, versions, removed)
    say(problem is None, f"индекс сходится с диском {problem or ''}")

    # ---- Испорченный файл индекса
    for how in ("обрезан наполовину", "обрезан до нуля", "середина затёрта"):
        side.stop()
        edit(versions, removed, rnd, 5)
        path = index_file()
        size = os.path.getsize(path)
        with open(path, "r+b") as f:
            if how == "обрезан наполовину":
                f.truncate(size // 2)
            elif how == "обрезан до нуля":
                f.truncate(0)
            else:
                f.seek(size // 2)
                f.write(os.urandom(4096))
        side.start()
        ready = side.wait_ready()
        problem = agrees(side, versions, removed) if ready else "демон не дошёл до ready"
        say(problem is None, f"файл индекса {how}: после запуска сходится {problem or ''}")

    # ---- kill -9 посреди записи
    bad = []
    for step in range(20):
        edit(versions, removed, rnd, rnd.choice([1, 3, 40]))
        time.sleep(rnd.uniform(0.0, 2.5))
        side.stop(hard=True)
        side.start()
        if not side.wait_ready():
            bad.append(f"шаг {step}: не ready")
            break
        problem = agrees(side, versions, removed)
        if problem:
            bad.append(f"шаг {step}: {problem}")
    say(not bad, f"kill -9 в случайный момент после правок, 20 раз: каждый раз сходится {bad[:2] if bad else ''}")

    # ---- Папка репозитория пропала и вернулась
    away = REPO + ".away"
    os.rename(REPO, away)
    seen = set()
    end = time.time() + 15
    while time.time() < end:
        seen.update(side.status())
        if seen - {"ready"}:
            break
        time.sleep(0.2)
    say(bool(seen - {"ready"}), f"папки нет: состояние {sorted(seen)}")
    os.rename(away, REPO)
    edit(versions, removed, rnd, 3)
    ready = side.wait_ready()
    problem = agrees(side, versions, removed) if ready else "не ready"
    say(problem is None and side.daemon.poll() is None, f"папка вернулась: демон жив, индекс сходится {problem or ''}")
    side.stop()

    if IMAGE:
        disk_full(rnd)
    shutil.rmtree(WORK, ignore_errors=True)
    print("ИТОГ: всё прошло" if not failed else f"ИТОГ: не прошло {len(failed)}")
    sys.exit(1 if failed else 0)


def disk_full(rnd):
    """Индексы на tmpfs 64 МБ в контейнере; место забивает файл-заполнитель."""
    name = f"faults-disk-{os.getpid()}"
    repo = os.path.join(WORK, "small")
    for i in range(300):
        path = os.path.join(repo, f"m_{i}.py")
        os.makedirs(repo, exist_ok=True)
        with open(path, "w") as f:
            f.write(f"def small_{i}_v0():\n    return 0\n")
    config = os.path.join(WORK, "small.toml")
    with open(config, "w") as f:
        f.write('[daemon]\nhttp_host = "127.0.0.1"\nhttp_port = 0\n[[paths]]\npath = "/repos/small"\nalias = "s"\n'
                'language = "python"\n')
    os.chmod(WORK, 0o755)
    subprocess.run(["docker", "run", "-d", "--name", name, "--read-only", "--tmpfs", "/tmp",
                    "--tmpfs", "/data/indexes:size=64m,uid=10001,gid=10001",
                    "-v", f"{repo}:/repos/small:ro", "-v", f"{config}:/data/code-index-home/daemon.toml:ro", IMAGE],
                   check=True, capture_output=True)

    def inside(*command, check=False):
        return subprocess.run(["docker", "exec", name, *command], capture_output=True, text=True, check=check)

    def ready():
        for _ in range(300):
            out = inside("bsl-indexer", "daemon", "status", "--json").stdout
            try:
                if [p.get("status") for p in json.loads(out).get("paths", [])] == ["ready"]:
                    return True
            except json.JSONDecodeError:
                pass
            time.sleep(0.2)
        return False

    def answer(word):
        hello = json.dumps({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "f", "version": "0"}}})
        call = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                           "params": {"name": "search_function", "arguments": {"repo": "s", "query": word}}})
        out = subprocess.run(["docker", "exec", "-i", name, "bsl-indexer", "serve", "--transport", "stdio", "--config",
                              "/data/code-index-home/daemon.toml"], input=hello + "\n" + call + "\n", capture_output=True,
                             text=True, timeout=60).stdout
        return out

    def found(word):
        return f'"name":"{word}"' in answer(word)

    try:
        say(ready() and found("small_7_v0"), "контейнер с индексами на tmpfs 64 МБ готов")
        inside("sh", "-c", "cat /dev/zero > /data/indexes/filler 2> /dev/null; df -k /data/indexes | tail -1")
        for i in range(0, 300, 7):
            with open(os.path.join(repo, f"m_{i}.py"), "w") as f:
                f.write(f"def small_{i}_v1():\n    return 1\n")
        time.sleep(6)
        alive = inside("bsl-indexer", "daemon", "status", "--json").returncode == 0
        # Правки в памяти есть, а записать их нельзя: верный ответ - прежняя находка либо явная ошибка о месте,
        # но не «ничего не найдено».
        text = answer("small_8_v0")
        honest = '"name":"small_8_v0"' in text or ("No space left" in text and '"status":"error"' in text)
        say(alive and honest, "места нет: демон жив, ответ - прежняя находка или ошибка «нет места», а не пустота")
        inside("rm", "-f", "/data/indexes/filler", check=True)
        with open(os.path.join(repo, "m_1.py"), "w") as f:
            f.write("def small_1_v2():\n    return 2\n")
        seen = False
        for _ in range(150):
            if found("small_7_v1") and found("small_1_v2"):
                seen = True
                break
            time.sleep(0.2)
        say(seen and not found("small_7_v0"), "место освободили: правки видны, старые версии ушли")
    finally:
        subprocess.run(["docker", "rm", "-f", name], capture_output=True)
        subprocess.run(["docker", "run", "--rm", "-v", f"{WORK}:/w", "--entrypoint", "rm", "debian:trixie-slim", "-rf",
                        "/w/small"], capture_output=True)


if __name__ == "__main__":
    main()
