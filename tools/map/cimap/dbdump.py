"""Снимок базы индекса в виде, не зависящем от порядка вставки и номеров строк.

Служит двум проверкам: «точечное обновление = полная пересборка» и внутренняя
целостность таблиц. Базу открываем только на чтение, из копии.

У порта на Rattle базы SQLite нет: индекс лежит в index.rattle и bsl.rattle. Его выгружает программа
`rattle/compare/map_dump`, а здесь из выгрузки собирается временная база с теми же таблицами, поэтому
все проверки ниже читают оригинал и порт одними и теми же запросами.
"""

from __future__ import annotations

import json
import os
import shutil
import sqlite3
import subprocess
import tempfile
import unicodedata
from pathlib import Path

# Столбцы, которые законно отличаются между двумя сборками одного содержимого.
VOLATILE = {"id", "indexed_at", "updated_at", "mtime", "content_blob", "file_id"}
# Служебное состояние сборки, а не данные ответа.
SKIP_TABLES = {"index_state", "sqlite_sequence", "embedding_meta", "sqlite_stat1", "sqlite_stat4",
               "module_variable_state"}
PORT_FILES = ("index.rattle", "index.rattle.changes")
# Программа выгрузки индекса порта. Путь можно задать ключом --dump или переменной CIMAP_DUMP.
DUMPER = Path(os.environ.get("CIMAP_DUMP") or Path(__file__).resolve().parents[3] / "rattle/compare/map_dump/target/release/map_dump")
# Записи, которые поиск порта по словам находит целиком: вместо таблиц FTS5 оригинала.
WORDS = {"functions": "fts_functions", "classes": "fts_classes", "text_contents": "fts_text_files", "procedure_enrichment": "fts_procedure_enrichment"}
CHECKS = "port_checks"


def add_functions(conn: sqlite3.Connection) -> None:
    """Индексы базы построены по функции самого сервера; без неё SQLite не проверит целостность."""
    conn.create_function("unicode_nfc", 1, lambda s: unicodedata.normalize("NFC", s) if isinstance(s, str) else s, deterministic=True)


def from_port(repo: Path) -> sqlite3.Connection:
    """База с таблицами оригинала, собранная из выгрузки индекса порта."""
    if not DUMPER.is_file():
        raise FileNotFoundError(f"нет программы {DUMPER}: соберите rattle/compare/map_dump")
    run = subprocess.run([str(DUMPER), str(repo)], capture_output=True, timeout=300, stdin=subprocess.DEVNULL, check=False)
    if run.returncode != 0:
        raise sqlite3.DatabaseError(f"индекс порта не читается, код {run.returncode}: {run.stderr.decode('utf-8', 'replace').strip()[-400:]}")
    conn = sqlite3.connect(":memory:")
    add_functions(conn)
    conn.execute(f"CREATE TABLE {CHECKS} (key TEXT, tbl TEXT, title TEXT, ok INTEGER, actual TEXT)")
    conn.execute("CREATE TABLE index_state (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
    for line in run.stdout.decode("utf-8", "replace").split("\n"):
        if not line:
            continue
        o = json.loads(line)
        if "schema" in o:
            for sql in o["schema"]:
                conn.execute(sql)
        elif o.get("bsl"):  # данные 1С построены и относятся к этому же состоянию индекса
            conn.execute("INSERT INTO index_state VALUES ('extras_build_complete', '1')")
        elif "columns" in o:
            names, marks = ", ".join(f'"{c}"' for c in o["columns"]), ", ".join("?" * len(o["columns"]))
            conn.executemany(f'INSERT INTO "{o["table"]}" ({names}) VALUES ({marks})', o["rows"])
        elif "known" in o:
            conn.execute(f"CREATE TABLE {WORDS[o['known']]} (id INTEGER PRIMARY KEY)")
            conn.executemany(f"INSERT INTO {WORDS[o['known']]} VALUES (?)", [(n,) for n in o["rows"]])
        elif "check" in o:
            conn.execute(f"INSERT INTO {CHECKS} VALUES (?, ?, ?, ?, ?)", (o["check"].replace(o["table"], WORDS.get(o["table"], ""), 1) if o["check"].startswith("fts.") else o["check"],
                                                                            o["table"], o["title"], int(o["ok"]), o["actual"]))
    conn.commit()
    return conn


def is_port(conn: sqlite3.Connection) -> bool:
    return conn.execute("SELECT 1 FROM sqlite_master WHERE name = ?", (CHECKS,)).fetchone() is not None


def open_copy(repo: Path) -> tuple[sqlite3.Connection, Path]:
    """Открыть копию базы вместе с журналом WAL: сама база занята демоном."""
    src = repo / ".code-index"
    tmp = Path(tempfile.mkdtemp(prefix="cimap-db-"))
    for name in ("index.db", "index.db-wal"):
        if (src / name).is_file():
            shutil.copy2(src / name, tmp / name)
    if not (tmp / "index.db").is_file():
        shutil.rmtree(tmp, ignore_errors=True)
        if any((src / name).is_file() for name in PORT_FILES):
            return from_port(repo), tmp
        raise FileNotFoundError(f"нет базы {src / 'index.db'}")
    conn = sqlite3.connect(tmp / "index.db")
    conn.text_factory = lambda b: b.decode("utf-8", "replace")
    add_functions(conn)
    return conn, tmp


def close_copy(conn: sqlite3.Connection, tmp: Path) -> None:
    conn.close()
    shutil.rmtree(tmp, ignore_errors=True)


def tables(conn: sqlite3.Connection) -> dict[str, dict]:
    """Все таблицы: {имя: {kind: table|fts|shadow|words|checks, columns: [...]}}; две последние - у порта."""
    rows = conn.execute("SELECT name, sql FROM sqlite_master WHERE type='table'").fetchall()
    virtual = {n for n, s in rows if s and "VIRTUAL TABLE" in s.upper()}
    out = {}
    for name, _sql in rows:
        if name.startswith("sqlite_"):
            continue
        shadow = any(name.startswith(v + "_") and name[len(v) + 1:] in
                     {"data", "idx", "content", "docsize", "config"} for v in virtual)
        try:
            cols = [r[1] for r in conn.execute(f'PRAGMA table_info("{name}")')]
        except sqlite3.Error:
            cols = []
        kind = "fts" if name in virtual else "shadow" if shadow else "checks" if name == CHECKS else "words" if name in WORDS.values() else "table"
        out[name] = {"kind": kind, "columns": cols}
    return out


def dump(repo: Path) -> dict[str, list[str]]:
    """{таблица: отсортированные строки без служебных столбцов}, file_id → path."""
    conn, tmp = open_copy(repo)
    try:
        info = tables(conn)
        paths = dict(conn.execute("SELECT id, path FROM files"))
        out: dict[str, list[str]] = {}
        for name, meta in info.items():
            if meta["kind"] != "table" or name in SKIP_TABLES:
                continue
            cols = meta["columns"]
            keep = [c for c in cols if c not in VOLATILE]
            sel = keep + (["file_id"] if "file_id" in cols else [])
            if not sel:
                continue
            quoted = ", ".join(f'"{c}"' for c in sel)
            rows = []
            for row in conn.execute(f'SELECT {quoted} FROM "{name}"'):
                vals = list(row)
                if "file_id" in cols:
                    vals[-1] = "file:" + str(paths.get(vals[-1], f"НЕТ ФАЙЛА id={vals[-1]}"))
                rows.append(" ¦ ".join(f"{c}={v!r}" for c, v in zip(sel, vals)))
            out[name] = sorted(rows)
        if is_port(conn):  # поиск, который разошёлся с записями, - такая же разница двух индексов
            out[CHECKS] = sorted(f"{k}: {a}" for k, a in conn.execute(f"SELECT key, actual FROM {CHECKS} WHERE NOT ok"))
        return out
    finally:
        close_copy(conn, tmp)


def diff(a: dict[str, list[str]], b: dict[str, list[str]]) -> dict[str, dict[str, list[str]]]:
    """Построчная разница снимков: {таблица: {only_a: [...], only_b: [...]}}."""
    from collections import Counter
    out = {}
    for name in sorted(set(a) | set(b)):
        ca, cb = Counter(a.get(name, [])), Counter(b.get(name, []))
        if ca != cb:
            out[name] = {"only_a": sorted((ca - cb).elements()), "only_b": sorted((cb - ca).elements())}
    return out
