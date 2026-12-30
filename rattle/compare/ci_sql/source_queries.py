#!/usr/bin/env python3
"""Запросы, которые есть в исходниках и документах оригинала.

source_queries.py ПАПКА_ОРИГИНАЛА БАЗА > ВХОД

Берёт строковые литералы Rust, начинающиеся с SELECT или WITH (в том числе в подсказках
и описаниях инструментов), и запросы из *.md и *.py. Литералы с подстановками {…}
пропускает. Значения параметров подбирает по столбцу, с которым параметр сравнивают.
"""

import json
import pathlib
import re
import sqlite3
import sys

LITERAL = re.compile(r'r#"(.*?)"#|"((?:[^"\\]|\\.)*)"', re.S)
QUERY = re.compile(r"\s*(SELECT|WITH)\s", re.I)
INNER = re.compile(r'[`"“«]((?:SELECT|WITH)\s[^`"”»]*?)[`"”»]', re.S)


def unescape(text):
    text = re.sub(r"\\\n\s*", "", text)
    table = {"n": "\n", "t": "\t", '"': '"', "\\": "\\", "'": "'", "r": "\r", "0": "\0"}
    return re.sub(r"\\(.)", lambda m: table.get(m[1], m[0]), text)


def texts(root):
    for path in sorted(root.rglob("*")):
        if "target" in path.parts or not path.is_file():
            continue
        if path.suffix == ".rs":
            for raw, plain in LITERAL.findall(path.read_text(encoding="utf-8")):
                text = raw or unescape(plain)
                yield text
                yield from INNER.findall(text)
        elif path.suffix in (".md", ".py"):
            yield from INNER.findall(path.read_text(encoding="utf-8"))


def value(base, columns, name):
    """Самое частое непустое значение столбца."""
    if name == "repo":
        return "default"
    for table in columns.get(name, []):
        row = base.execute(
            f'SELECT "{name}" FROM "{table}" WHERE "{name}" IS NOT NULL AND "{name}" <> \'\' '
            f"GROUP BY 1 ORDER BY count(*) DESC LIMIT 1"
        ).fetchone()
        if row and isinstance(row[0], (str, int, float)):
            return row[0]
    return 1


def main():
    root, base = pathlib.Path(sys.argv[1]), sqlite3.connect(f"file:{sys.argv[2]}?mode=ro", uri=True)
    columns = {}
    for (table,) in base.execute("SELECT name FROM sqlite_schema WHERE type = 'table'").fetchall():
        if not table.startswith(("fts_", "sqlite_")):
            for row in base.execute(f'PRAGMA table_info("{table}")'):
                columns.setdefault(row[1], []).append(table)
    seen = set()
    for text in texts(root):
        if not QUERY.match(text) or re.search(r"\{\w*\}", text) or text in seen:
            continue
        seen.add(text)
        numbered = [int(n) for n in re.findall(r"\?(\d+)", text)]
        count = max(numbered) if numbered else text.count("?")
        params = [1] * count
        order = 0
        for m in re.finditer(r"(?:(\w+)\s*(?:=|<>|!=|>=?|<=?|LIKE|GLOB|COLLATE\s+\w+\s*=)\s*)?\?(\d*)", text):
            order += 1
            at = int(m[2]) if m[2] else order
            if m[1] and 0 < at <= count:
                params[at - 1] = value(base, columns, m[1])
        out = {"sql": text}
        if count:
            out["params"] = params
        print(json.dumps(out, ensure_ascii=False))


main()
