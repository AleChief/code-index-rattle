#!/usr/bin/env python3
"""add_cases.py ОРИГИНАЛ КОРЕНЬ ИМЯ ВЫЗОВЫ FIXTURES — добавить базу и вызовы к эталону тестов крейта.

ОРИГИНАЛ — программа `original`, КОРЕНЬ проиндексирован `bsl-indexer index`, ВЫЗОВЫ — строки
{"kind", "args"}. Прежние вызовы с этим ИМЕНЕМ заменяются. Ответы затем снимает `cases`."""
import hashlib
import json
import subprocess
import sys

original, root, name, calls, fixtures = sys.argv[1:]
# Служебные таблицы и те, что этим инструментам не нужны.
SKIPPED = {"config_manifest", "repo_state", "extras_state", "index_state", "phase_state", "imports", "classes",
           "module_variable_state", "file_contents", "text_contents"}
tables = {}
for line in subprocess.run([original, "dump", root], capture_output=True, text=True, check=True).stdout.splitlines():
    row = json.loads(line)
    if isinstance(row, dict):
        table = tables[row["table"]] = {"columns": row["columns"], "rows": []}
    else:
        table["rows"].append(row)
tables = {key: value for key, value in sorted(tables.items()) if value["rows"] and key not in SKIPPED}
text = json.dumps(tables, ensure_ascii=False, separators=(",", ":"))
key = hashlib.sha256(text.encode()).hexdigest()[:16]


def rewrite(file, keep, added):
    path = f"{fixtures}/{file}"
    with open(path) as source:
        lines = [line for line in source.read().splitlines() if keep(json.loads(line))]
    with open(path, "w") as target:
        target.write("\n".join(lines + added) + "\n")


with open(calls) as source:
    cases = [json.loads(line) for line in source]
old = {json.loads(line)["db"] for line in open(f"{fixtures}/cases.jsonl") if json.loads(line)["test"] == name}
rewrite("databases.jsonl", lambda item: item["db"] not in old | {key},
        [f'{{"db":"{key}","tables":{text},"disk":null}}'])
rewrite("cases.jsonl", lambda item: item["test"] != name,
        [json.dumps({"test": name, "number": number, "kind": case["kind"], "args": case["args"], "db": key, "root": None,
                     "response": None}, ensure_ascii=False, separators=(",", ":")) for number, case in enumerate(cases)])
print(key, len(cases), "вызовов,", len(text), "байт базы")
