#!/usr/bin/env python3
"""Эталон для ci_sql: оригинальный bsl_sql поверх настоящего SQLite.

reference.py canon БАЗА ПАПКА    — копия базы в ПАПКА/.code-index/index.db с порядком
                                   строк порта: файлы по пути, номера подряд
reference.py dump ПАПКА ФАЙЛ     — все таблицы в файл, который читает crates/ci_bsl_sql/examples/compare.rs
reference.py run BSL_INDEXER ПАПКА ВХОД ВЫХОД [cap]
                                 — ответы инструмента; ВХОД — аргументы JSON по строке,
                                   ВЫХОД — «миллисекунды<TAB>ответ»; без cap ответ не обрезан

Нужен пакет zstandard.
"""

import http.server
import json
import os
import sqlite3
import struct
import subprocess
import sys
import threading
import time
import unicodedata
import urllib.parse

SHADOW = ("_data", "_idx", "_docsize", "_config", "_content")
PLAIN = "SELECT {0} FROM src.{1} f ORDER BY f.id"
BY_FILE = "SELECT m.new, {0} FROM src.{1} f JOIN fmap m ON m.old = f.file_id ORDER BY m.new"


def connect(path):
    db = sqlite3.connect(path, uri=True, isolation_level=None)
    db.create_function("unicode_nfc", 1, lambda s: unicodedata.normalize("NFC", s), deterministic=True)
    return db


def text_of(blob):
    import zstandard

    if not blob:
        return b""
    try:
        return zstandard.ZstdDecompressor().decompressobj().decompress(blob)
    except zstandard.ZstdError:
        return blob


def copy_table(db, table, columns):
    names = ", ".join(columns[1:])
    if table == "files":
        query = f"SELECT m.new, {names} FROM src.files f JOIN fmap m ON m.old = f.id ORDER BY m.new"
    elif table in ("file_contents", "text_contents", "file_parse_issues"):
        query = BY_FILE.format(names, table)
    elif table in ("functions", "classes", "imports", "calls", "variables"):
        names = ", ".join(columns[2:])
        query = BY_FILE.format(names, table) + ", f.id"
        columns = columns[1:]
    elif table == "dcs_datasets":
        db.execute(
            "CREATE TEMP TABLE dmap AS SELECT id AS old, row_number() OVER (ORDER BY id) AS new FROM src.dcs_datasets"
        )
        parent = "(SELECT new FROM dmap WHERE old = f.parent_id)"
        columns = columns[1:]
        query = PLAIN.format(", ".join(parent if c == "parent_id" else c for c in columns), table)
    elif columns[0] == "id":
        columns = columns[1:]
        query = PLAIN.format(names, table)
    elif table == "config_manifest":
        query = f"SELECT * FROM src.{table}"
    else:
        query = f"SELECT * FROM src.{table} ORDER BY rowid"
    db.execute(f"INSERT INTO {table}({', '.join(columns)}) {query}")


def canon(source, folder):
    os.makedirs(os.path.join(folder, ".code-index"), exist_ok=True)
    target = os.path.join(folder, ".code-index", "index.db")
    if os.path.exists(target):
        os.remove(target)
    db = connect(target)
    db.executescript("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA cache_size=-400000")
    db.execute(f"ATTACH 'file:{source}?mode=ro' AS src")
    tables = []
    for kind, name, sql in db.execute("SELECT type, name, sql FROM src.sqlite_master ORDER BY rowid").fetchall():
        if sql is None or name.startswith("sqlite_") or (name.startswith("fts_") and name.endswith(SHADOW)):
            continue
        db.execute(sql)
        if kind == "table" and not sql.startswith("CREATE VIRTUAL"):
            tables.append(name)
    db.execute("BEGIN")
    db.execute("CREATE TEMP TABLE fmap AS SELECT id AS old, row_number() OVER (ORDER BY path) AS new FROM src.files")
    db.execute("CREATE INDEX temp.fmap_old ON fmap(old)")
    for table in tables:
        copy_table(db, table, [row[1] for row in db.execute(f"PRAGMA src.table_info({table})")])
    for number, blob in db.execute("SELECT file_id, content_blob FROM text_contents ORDER BY file_id").fetchall():
        body = text_of(blob).decode("utf-8", "replace")
        db.execute("INSERT INTO fts_text_files(rowid, content) VALUES (?, ?)", (number, body))
    db.execute("COMMIT")
    db.execute("DETACH src")
    db.execute("ANALYZE")
    db.close()


def cell(value):
    if value is None:
        return b"n"
    if isinstance(value, int):
        return b"i%d\n" % value
    if isinstance(value, float):
        return b"r%d\n" % struct.unpack("<Q", struct.pack("<d", value))
    kind = b"b" if isinstance(value, bytes) else b"t"
    body = value if isinstance(value, bytes) else value.encode("utf-8")
    return b"%s%d\n" % (kind, len(body)) + body


def dump(folder, target):
    """`T имя столбцов строк`, имена столбцов по строке, затем ячейки."""
    db = connect("file:" + os.path.join(folder, ".code-index", "index.db") + "?mode=ro")
    db.text_factory = lambda b: b.decode("utf-8", "replace")
    names = "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'fts~_%' ESCAPE '~' ORDER BY rowid"
    with open(target, "wb") as out:
        for (table,) in db.execute(names).fetchall():
            order = "" if table == "config_manifest" else " ORDER BY rowid"
            count = db.execute(f"SELECT count(*) FROM {table}").fetchone()[0]
            rows = db.execute(f"SELECT * FROM {table}{order}")
            columns = [column[0] for column in rows.description]
            out.write(f"T {table} {len(columns)} {count}\n".encode())
            for column in columns:
                out.write(column.encode() + b"\n")
            blob = columns.index("content_blob") if "content_blob" in columns else -1
            for row in rows:
                for at, value in enumerate(row):
                    out.write(cell(text_of(value).decode("utf-8", "replace") if at == blob else value))


class Ready(http.server.BaseHTTPRequestHandler):
    """Вместо демона: настоящий переиндексировал бы папку, где есть только база."""

    def do_GET(self):
        query = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
        body = json.dumps({"path": query.get("path", [""])[0], "status": "ready"}).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class Server:
    def __init__(self, program, folder, cap):
        folder = os.path.abspath(folder)
        home = os.path.join(folder, "home")
        os.makedirs(home, exist_ok=True)
        self.daemon = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Ready)
        threading.Thread(target=self.daemon.serve_forever, daemon=True).start()
        with open(os.path.join(home, "daemon.json"), "w", encoding="utf-8") as out:
            port = self.daemon.server_address[1]
            started = "2026-01-01T00:00:00Z"
            info = {"pid": os.getpid(), "version": "1.26.0", "http_host": "127.0.0.1", "http_port": port}
            json.dump(dict(info, started_at=started), out)
        with open(os.path.join(home, "daemon.toml"), "w", encoding="utf-8") as out:
            out.write(f"[cap]\ncap_enabled = {'true' if cap else 'false'}\n\n")
            out.write(f'[[paths]]\npath = "{folder}"\nalias = "default"\nlanguage = "bsl"\n')
        command = [program, "serve", "--config", os.path.join(home, "daemon.toml")]
        env = dict(os.environ, CODE_INDEX_HOME=home)
        self.log = open(os.path.join(folder, "server.log"), "w", encoding="utf-8")
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.log, env=env)
        self.number = 0
        client = {"name": "compare", "version": "1"}
        self.call("initialize", {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": client})
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message):
        self.process.stdin.write(json.dumps(message, ensure_ascii=False).encode("utf-8") + b"\n")
        self.process.stdin.flush()

    def call(self, method, params):
        self.number += 1
        self.send({"jsonrpc": "2.0", "id": self.number, "method": method, "params": params})
        while True:
            line = self.process.stdout.readline()
            if not line:
                raise SystemExit("сервер оригинала завершился, см. server.log")
            answer = json.loads(line)
            if answer.get("id") == self.number:
                return answer

    def stop(self):
        self.process.stdin.close()
        self.process.wait(timeout=20)
        self.daemon.shutdown()


def run(program, folder, source, target, cap):
    server = Server(program, folder, cap)
    try:
        with open(source, encoding="utf-8") as lines, open(target, "w", encoding="utf-8") as out:
            for line in lines:
                if not line.strip():
                    continue
                arguments = dict(json.loads(line), repo="default")
                start = time.monotonic()
                answer = server.call("tools/call", {"name": "bsl_sql", "arguments": arguments})
                spent = (time.monotonic() - start) * 1000
                result = answer.get("result")
                body = result["content"][0]["text"] if result else json.dumps(answer, ensure_ascii=False)
                out.write(f"{spent:.1f}\t{body.replace(chr(10), ' ')}\n")
    finally:
        server.stop()


def main():
    words = sys.argv[1:]
    if words[:1] == ["canon"] and len(words) == 3:
        canon(*words[1:])
    elif words[:1] == ["dump"] and len(words) == 3:
        dump(*words[1:])
    elif words[:1] == ["run"] and len(words) in (5, 6):
        run(*words[1:5], cap=words[5:] == ["cap"])
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
