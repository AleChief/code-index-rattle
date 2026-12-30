#!/usr/bin/env python3
"""table.py ПАПКА: сводит строки run.py и журналы proof-mutants.py в таблицу «кто заметил ошибку»."""
import json
import re
import sys
from pathlib import Path

rows = [json.loads(line) for f in sorted(Path(sys.argv[1]).rglob("*.jsonl")) for line in f.read_text(encoding="utf-8").splitlines()]
proofs = {}
for f in Path(sys.argv[1]).rglob("proof-*.txt"):
    for mark, name in re.findall(r"^(отклонена|ПРОШЛА)  (.+?)(?:: error.*|: )?$", f.read_text(encoding="utf-8"), re.M):
        proofs[name] = mark == "отклонена"
base = {}
for r in rows:
    if r["name"] == "без ошибки":
        tests, checks = base.setdefault(r["side"], (set(), set()))
        tests.update(r.get("tests", []))
        checks.update(r.get("map", []))
        print(f"без ошибки, {r['side']}, доля {r['share']}: тестов не прошло {len(r.get('tests', []))}, карта {len(r.get('map', []))} из {r.get('map_total')}, {r.get('build', 'собрано')}")


def seen(row, key):
    if key not in row:
        return row.get("build", "нет данных")
    new = [x for x in row[key] if x not in base[row["side"]][key == "map"]]
    return f"заметили ({len(new)})" if new else "НЕТ"


for side in ("original", "port"):
    print(f"\n## {side}\n\n| Ошибка | Тесты | Карта | Компилятор Rattle |\n|---|---|---|---|")
    mine = [r for r in rows if r["side"] == side and r["name"] != "без ошибки"]
    for r in mine:
        proof = {True: "отклонил", False: "ПРОПУСТИЛ"}.get(proofs.get(r["name"]), "-") if side == "port" else "-"
        print(f"| {r['name']} | {seen(r, 'tests')} | {seen(r, 'map')} | {proof} |")
    for key in ("tests", "map"):
        good = sum(seen(r, key).startswith("заметили") for r in mine)
        print(f"{key}: заметили {good} из {sum(key in r for r in mine)}")
print(f"\nкомпилятор: отклонил {sum(proofs.values())} из {len(proofs)}")
