#!/usr/bin/env python3
"""Сверка ci_bsl_graph с базой оригинала.

reference.py ПАПКА РАБОЧАЯ_ПАПКА — в ПАПКЕ должен лежать .code-index/index.db
(создаёт `bsl-indexer index ПАПКА`). Вход порта берётся из этой же базы: файлы,
разбор и метаданные, поэтому расхождения относятся только к ci_bsl_graph. Строки, которые
не совпали, остаются в РАБОЧЕЙ_ПАПКЕ в файлах ТАБЛИЦА.diff.
"""

import collections
import json
import os
import sqlite3
import subprocess
import sys

TABLES = {
    "call_graph": ("proc_call_graph", "caller_proc_key callee_proc_name callee_proc_key call_type"),
    "exported_procs": ("exported_procs", "path name kind owner folder"),
    "direct_edge_files": ("direct_edge_files", "caller callee source_file"),
    "module_variable_users": ("module_variable_users", "file caller qualifier literal variable"),
    "code_usages": (
        "metadata_code_usages",
        "object_ref object_ref_key member_path usage_kind file_path line",
    ),
    "terms": ("procedure_enrichment", "proc_key terms signature"),
}
FILE_COLUMN = {"code_usages": 4, "exported_procs": 0}


def text_of(path):
    data = open(path, "rb").read()
    if data[:2] in (b"\xff\xfe", b"\xfe\xff"):
        return data.decode("utf-16", "replace")
    return data.decode("utf-8", "replace")


def rows(db, table, columns, order="rowid"):
    names = columns.split()
    for row in db.execute(f"SELECT {', '.join(names)} FROM {table} ORDER BY {order}"):
        yield dict(zip(names, row))


def export(db, root, target):
    parts = {"functions": {}, "calls": {}, "variables": {}}
    for table, columns in (
        ("functions", "name line_start args docstring body override_type override_target"),
        ("calls", "caller callee"),
        ("variables", "name value"),
    ):
        for row in rows(db, table, "file_id " + columns, "id"):
            parts[table].setdefault(row.pop("file_id"), []).append(row)
    with open(target, "w", encoding="utf-8") as out:
        meta = {
            "root": os.path.abspath(root),
            "modules": list(rows(db, "metadata_modules", "full_name object_name module_type code_path extension_name")),
            "objects": list(rows(db, "metadata_objects", "full_name synonym")),
            "forms": list(rows(db, "metadata_forms", "owner_full_name form_name handlers_json source_paths_json")),
            "subscriptions": list(rows(db, "event_subscriptions", "event handler_module handler_proc")),
        }
        out.write(json.dumps(meta, ensure_ascii=False) + "\n")
        for file in rows(db, "files", "id path language"):
            path = file["path"]
            wanted = path.lower().endswith((".bsl", ".xml"))
            item = {"path": path, "language": file["language"]}
            item["content"] = text_of(os.path.join(root, path)) if wanted else ""
            for table, found in parts.items():
                item[table] = found.get(file["id"], [])
            out.write(json.dumps(item, ensure_ascii=False) + "\n")


def compare(db, name, actual):
    table, columns = TABLES[name]
    expected = [tuple(row.values()) for row in rows(db, table, columns)]
    actual = [tuple(row) for row in actual]
    missing = collections.Counter(expected)
    missing.subtract(actual)
    lost = [row for row, count in missing.items() for _ in range(count)]
    extra = [row for row, count in missing.items() for _ in range(-count)]
    order = "порядок тот же" if expected == actual else "порядок другой"
    if name in FILE_COLUMN and expected != actual:
        at = FILE_COLUMN[name]
        groups = [collections.defaultdict(list), collections.defaultdict(list)]
        for group, found in zip(groups, (expected, actual)):
            for row in found:
                group[row[at]].append(row)
        wrong = sum(1 for path in groups[0] if groups[0][path] != groups[1].get(path))
        order += f", файлов с другим порядком строк: {wrong}"
    print(f"{name}: эталон {len(expected)}, порт {len(actual)}, нет {len(lost)}, лишних {len(extra)}; {order}")
    return lost, extra


def main():
    root, work = sys.argv[1], sys.argv[2]
    os.makedirs(work, exist_ok=True)
    db = sqlite3.connect(f"file:{root}/.code-index/index.db?mode=ro", uri=True)
    source, result = os.path.join(work, "input.jsonl"), os.path.join(work, "output.jsonl")
    export(db, root, source)
    manifest = os.path.join(os.path.dirname(os.path.abspath(__file__)), "Cargo.toml")
    command = ["cargo", "run", "--quiet", "--release", "--manifest-path", manifest, "--", source, result]
    subprocess.run(command, check=True)
    found = collections.defaultdict(list)
    for line in open(result, encoding="utf-8"):
        row = json.loads(line)
        found[row[0]].append(row[1:])
    bad = 0
    for name in TABLES:
        lost, extra = compare(db, name, found[name])
        bad += len(lost) + len(extra)
        with open(os.path.join(work, f"{name}.diff"), "w", encoding="utf-8") as out:
            for mark, differ in (("-", lost), ("+", extra)):
                for row in differ:
                    out.write(mark + json.dumps(row, ensure_ascii=False) + "\n")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
