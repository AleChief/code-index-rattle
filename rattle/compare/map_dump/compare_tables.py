#!/usr/bin/env python3
"""Таблицы индекса порта против таблиц оригинала на одном и том же репозитории, строка в строку.

    python3 rattle/compare/map_dump/compare_tables.py ОРИГИНАЛ/bsl-indexer ПОРТ/ci_mcp ПУТЬ/map_dump ЯЗЫК РЕПОЗИТОРИЙ [--samples N] [--daemon]

Обе программы индексируют копию репозитория с нуля командой `index --force`, с `--daemon` - демоном. Команда `index` оригинала не читает
`language` из настроек, поэтому таблицы 1С у проекта с выгрузками в глубоких папках сверяются только через демон. Строка сравнивается без номеров и времени,
вместо file_id подставлен путь. Код 0 - таблицы совпали, 1 - есть разница, 2 - одна из программ не построила индекс.
"""
import argparse
import collections
import hashlib
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path

VOLATILE = {"id", "indexed_at", "updated_at", "mtime", "content_blob", "file_id"}
SKIP = {"index_state", "embedding_meta", "module_variable_state"}
# Файлы индексов обоих программ, чтобы копия начиналась с чистой папки.
OWN = shutil.ignore_patterns(".code-index", ".git")


def key(table: str, row: dict) -> bytes:
    return hashlib.md5(json.dumps([table, row], ensure_ascii=False, sort_keys=True, default=str).encode("utf-8", "surrogatepass")).digest()


def original_rows(db: Path):
    conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    conn.text_factory = lambda b: b.decode("utf-8", "replace")
    paths = dict(conn.execute("SELECT id, path FROM files"))
    for name, sql in conn.execute("SELECT name, sql FROM sqlite_master WHERE type = 'table'").fetchall():
        if name in SKIP or name.startswith(("sqlite_", "fts_")) or "VIRTUAL" in (sql or "").upper():
            continue
        cols = [r[1] for r in conn.execute(f'PRAGMA table_info("{name}")') if r[1] != "content_blob"]
        names = ", ".join(f'"{c}"' for c in cols)
        for row in conn.execute(f'SELECT {names} FROM "{name}"'):
            yield name, clean(dict(zip(cols, row)), paths)


def port_rows(dumper: str, repo: Path):
    run = subprocess.Popen([dumper, str(repo), "--no-check"], stdout=subprocess.PIPE)
    paths = {}
    for line in run.stdout:
        o = json.loads(line)
        if "columns" not in o:
            continue
        for row in o["rows"]:
            row = dict(zip(o["columns"], row))
            if o["table"] == "files":
                paths[row["id"]] = row["path"]
            row.pop("content_blob", None)
            yield o["table"], clean(row, paths)
    if run.wait() != 0:
        sys.exit(2)


def by_daemon(binary: str, repo: Path, home: Path) -> str:
    """Индекс строит демон. Пустая строка - готов, иначе последнее, что он ответил."""
    env = {**os.environ, "CODE_INDEX_HOME": str(home)}
    with open(home / "daemon.out", "wb") as log:
        daemon = subprocess.Popen([binary, "daemon", "run"], env=env, stdout=log, stderr=log)
    try:
        answer = ""
        end = time.monotonic() + 900
        while time.monotonic() < end and daemon.poll() is None:
            time.sleep(0.5)
            answer = subprocess.run([binary, "daemon", "status", "--json"], env=env, capture_output=True, text=True, check=False).stdout
            if '"ready"' in answer:
                return ""
        return answer or f"демон завершился с кодом {daemon.poll()}"
    finally:
        daemon.terminate()
        daemon.wait()


def clean(row: dict, paths: dict) -> dict:
    out = {k: v for k, v in row.items() if k not in VOLATILE}
    if "file_id" in row:
        out["file"] = paths.get(row["file_id"], f"НЕТ ФАЙЛА {row['file_id']}")
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("original", "port", "dumper", "language", "repo"):
        ap.add_argument(name)
    ap.add_argument("--samples", type=int, default=3)
    ap.add_argument("--daemon", action="store_true", help="индекс строят демоны, а не команда index")
    ap.add_argument("--ignore", default="", help="столбцы через запятую, которые не сравнивать")
    args = ap.parse_args()
    global VOLATILE
    VOLATILE |= set(filter(None, args.ignore.split(",")))
    work = Path(tempfile.mkdtemp(prefix="tables-"))
    try:
        repo, home = work / "repo", work / "home"
        shutil.copytree(args.repo, repo, ignore=OWN, symlinks=True)
        home.mkdir()
        (home / "daemon.toml").write_text(f'[[paths]]\npath = {json.dumps(str(repo), ensure_ascii=False)}\nlanguage = "{args.language}"\n', encoding="utf-8")
        spent = []
        for binary in (args.original, args.port):
            began = time.monotonic()
            if args.daemon:
                trouble = by_daemon(binary, repo, home)
            else:
                r = subprocess.run([binary, "index", str(repo), "--force"], capture_output=True, env={**os.environ, "CODE_INDEX_HOME": str(home)}, check=False)
                trouble = f"код {r.returncode}\n{r.stderr.decode('utf-8', 'replace')[-1500:]}" if r.returncode else ""
            spent.append(time.monotonic() - began)
            if trouble:
                print(f"{binary}: {trouble}")
                return 2
        sides = (lambda: original_rows(repo / ".code-index/index.db"), lambda: port_rows(args.dumper, repo))
        seen, total = collections.Counter(), collections.Counter()
        for sign, side in ((1, sides[0]), (-1, sides[1])):
            for table, row in side():
                seen[key(table, row)] += sign
                total[table, sign] += 1
        wrong = {k: n for k, n in seen.items() if n}
        shown = {1: collections.defaultdict(list), -1: collections.defaultdict(list)}
        count = collections.Counter()
        if wrong:
            for sign, side in ((1, sides[0]), (-1, sides[1])):
                left = {k: abs(n) for k, n in wrong.items() if n * sign > 0}
                for table, row in side():
                    k = key(table, row)
                    if left.get(k):
                        left[k] -= 1
                        count[table, sign] += 1
                        shown[sign][table].append(row)
        rows = sum(n for (_t, s), n in total.items() if s == 1)
        print(f"{Path(args.repo).name}: строк у оригинала {rows}, индекс за {spent[0]:.1f} с и {spent[1]:.1f} с; только у оригинала {sum(n for (_, s), n in count.items() if s == 1)}, только у порта {sum(n for (_, s), n in count.items() if s == -1)}")
        for table in sorted({t for t, _s in count}):
            print(f"  {table}: из {total[table, 1]} только у оригинала {count[table, 1]}, только у порта {count[table, -1]}")
            for sign, who in ((1, "оригинал"), (-1, "порт")):
                for row in sorted(shown[sign][table], key=lambda r: json.dumps(r, ensure_ascii=False, sort_keys=True, default=str))[:args.samples]:
                    print(f"    {who}: " + json.dumps({k: (v[:160] if isinstance(v, str) else v) for k, v in row.items()}, ensure_ascii=False))
        return 1 if wrong else 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
