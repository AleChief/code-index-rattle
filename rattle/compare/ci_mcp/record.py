#!/usr/bin/env python3
"""Переснимает эталоны сервера у живого оригинала: ответы на те же строки клиента.

    python3 rattle/compare/ci_mcp/record.py ОРИГИНАЛ ПУСТАЯ_ПАПКА

ОРИГИНАЛ — программа `bsl-indexer`. Обновляет `original.txt`, `calls.txt`, `tools_one.json`
и `tools_two.json` в `crates/ci_mcp/tests`: строки `@` и `>` остаются, строки `<` пишутся
заново. Что в записи заменено, сказано в начале `original.rs` и `calls.rs`."""

import json
import os
import queue
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

TESTS = Path(__file__).resolve().parents[2] / "crates/ci_mcp/tests"
PORT_VERSION = "0.1.0"
APP = ('import os\n\n\nclass Service:\n    """Служба."""\n\n    def run(self, name: str) -> str:\n        return helper(name)\n\n\n'
       'def helper(value):\n    # TODO: проверить "кавычки"\n    return os.path.join("a", value)\n')


def folder(root, alias, kind):
    """Те же файлы, что создают тесты."""
    place = root / alias
    if kind == "original":
        files = {"a.py": "def helper():\n    pass\n"}
    elif alias == "one":
        files = {"src/app.py": APP, "README.md": "# Readme\n\nhelper text\n"}
    else:
        files = {"b.py": "def other():\n    pass\n"}
    for name, text in files.items():
        path = place / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    return place


class Session:
    def __init__(self, program, root, aliases, kind):
        env = dict(os.environ, CODE_INDEX_HOME=str(root / "home"), RUST_LOG="off")
        (root / "home").mkdir(parents=True)
        words, config = [program, "serve"], ""
        for alias in aliases:
            place = folder(root, alias, kind)
            config += f'[[paths]]\npath = "{place}"\nalias = "{alias}"\n'
            words += ["--path", f"{alias}={place}"]
        (root / "home/daemon.toml").write_text(config)
        self.daemon = subprocess.Popen([program, "daemon", "run"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(200):
            state = subprocess.run([program, "daemon", "status", "--json"], env=env, capture_output=True, text=True).stdout
            if state.count('"ready"') == len(aliases):
                break
            time.sleep(0.05)
        else:
            sys.exit("демон не готов: " + state)
        self.process = subprocess.Popen(words, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.lines = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.process.stdout:
            self.lines.put(line.decode().rstrip("\n"))
        self.lines.put(None)

    def ask(self, line, answers):
        """`answers` — ждать ли ответа: на уведомления сервер молчит."""
        self.process.stdin.write(line.encode() + b"\n")
        self.process.stdin.flush()
        try:
            return self.lines.get(timeout=20 if answers else 0.15)
        except queue.Empty:
            return None

    def close(self):
        self.process.stdin.close()
        self.process.wait(20)
        self.daemon.terminate()
        self.daemon.wait(20)


def hide(text, kind):
    text = re.sub(r'(serverInfo":\{"name":)"[^"]*","version":"[^"]*"', rf'\1"code-index-mcp","version":"{PORT_VERSION}"', text)
    if kind == "calls":
        text = re.sub(r'(indexed_at\\":\\")[^\\]*', r"\1T", text)
        text = re.sub(r'(indexed_at":")[^"]*', r"\1T", text)
        text = re.sub(r'(mtime(?:\\)?":)\d+', r"\g<1>0", text)
        text = re.sub(r'(compressed_bytes(?:\\)?":)\d+', lambda m: m[0] if "uncompressed" in m.string[max(0, m.start() - 2):m.end()] else m[1] + "0", text)
    return text


def record(program, work, name):
    kind = name.removesuffix(".txt")
    source = (TESTS / name).read_text().split("\n")
    out, session, count = [], None, 0
    for at, line in enumerate(source):
        if line.startswith("@ "):
            if session:
                session.close()
            count += 1
            session = Session(program, work / f"{kind}{count}", line[2:].split(" "), kind)
            out.append(line)
        elif line.startswith("> "):
            before = source[at + 1] if source[at + 1].startswith("< ") else None
            answer = session.ask(line[2:], before is not None)
            out.append(line)
            if answer is not None:
                # Списки и результаты инструментов протокольный эталон не хранит.
                out.append("< ..." if before == "< ..." else "< " + hide(answer, kind))
        elif not line.startswith("< "):
            out.append(line)
    session.close()
    (TESTS / name).write_text("\n".join(out))
    print(name, "сеансов", count, "строк", len(out))


def tools(program, work, name, aliases):
    session = Session(program, work / name, aliases, "calls")
    hello = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}
    session.ask(json.dumps({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": hello}), True)
    answer = session.ask('{"jsonrpc":"2.0","id":2,"method":"tools/list"}', True)
    session.close()
    head, tail = '{"jsonrpc":"2.0","id":2,"result":{"tools":', "}}"
    assert answer.startswith(head) and answer.endswith(tail), answer[:300]
    (TESTS / name).write_text(answer[len(head):-len(tail)] + "\n")
    print(name, "инструментов", len(json.loads(answer)["result"]["tools"]))


def main():
    program, work = str(Path(sys.argv[1]).resolve()), Path(sys.argv[2]).resolve()
    work.mkdir(parents=True, exist_ok=True)
    record(program, work, "original.txt")
    record(program, work, "calls.txt")
    tools(program, work, "tools_one.json", ["one"])
    tools(program, work, "tools_two.json", ["one", "two"])


main()
