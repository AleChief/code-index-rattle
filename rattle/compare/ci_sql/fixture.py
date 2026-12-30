#!/usr/bin/env python3
"""Ответы оригинала для crates/ci_sql/tests/fixtures/answers.jsonl.

fixture.py ДЛИНА ЗАПРОСЫ ЭТАЛОН СВЕРКА [ЗАПРОСЫ ЭТАЛОН СВЕРКА]... > answers.jsonl

Берёт запросы не длиннее ДЛИНА, которым не нужны таблицы индекса. Расхождения, известные по выводу
examples/compare, не прячет, а печатает в stderr: их место — DIFFERENCES.md.
"""

import json
import re
import sqlite3
import sys

SKIP = re.compile(r"random|pragma|sqlite_|'now'|current_|load_extension|date\(\)|time\(\)|julianday\(\)", re.I)


def free(sql):
    """Запрос не ссылается на таблицы; так проверяет пустая база."""
    try:
        sqlite3.connect(":memory:").execute("EXPLAIN " + sql)
    except sqlite3.Error as error:
        return "no such table" not in str(error)
    return True


def main():
    seen = set()
    short, files = int(sys.argv[1]), sys.argv[2:]
    for at in range(0, len(files), 3):
        queries, answers, compared = files[at : at + 3]
        text = open(compared, encoding="utf-8").read()
        bad = {int(n) for n in re.findall(r"^(\d+)\. ", text, re.M)}
        number = 0
        for query, answer in zip(open(queries, encoding="utf-8"), open(answers, encoding="utf-8")):
            number += 1
            args = json.loads(query)
            sql = args.get("sql")
            if set(args) != {"sql"} or not isinstance(sql, str) or sql in seen or SKIP.search(sql):
                continue
            if len(query) > short or not free(sql):
                continue
            result = json.loads(answer.split("\t", 1)[1])["result"]
            error = result.get("error", "SQL ")
            if not error.startswith("SQL ") or "normalized_literals" in result:
                continue
            if result.get("truncated") or len(answer) > 4000:
                continue
            seen.add(sql)
            if number in bad:
                print(f"не совпадает и пропущен: {sql}", file=sys.stderr)
                continue
            if "error" in result:
                out = {"sql": sql, "error": result["error"]}
            else:
                out = {"sql": sql, "columns": result["columns"], "rows": result["rows"]}
            print(json.dumps(out, ensure_ascii=False))


main()
