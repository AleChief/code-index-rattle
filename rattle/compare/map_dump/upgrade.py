#!/usr/bin/env python3
"""Индекс прежней сборки порта под новой и обратно: обновление и откат не портят данных.

    python3 rattle/compare/map_dump/upgrade.py ПРЕЖНЯЯ/ci_mcp НОВАЯ/ci_mcp НОВАЯ/map_dump РЕПОЗИТОРИЙ...

1. Прежняя сборка строит индекс, новая его обновляет: таблицы должны совпасть с построенными новой с нуля.
2. Новая строит, прежняя открывает и обновляет, потом снова новая: таблицы опять должны совпасть.
Код 0 - совпало всё, 1 - есть разница или команда не выполнилась.
"""
import collections
import json
import os
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from compare_tables import OWN, port_rows


def index(program: str, repo: Path) -> bool:
    # Настройки пользователя на индекс влиять не должны.
    env = {**os.environ, "CODE_INDEX_HOME": str(repo.parent)}
    return subprocess.run([program, "index", str(repo)], capture_output=True, env=env, check=False).returncode == 0


def tables(dumper: str, repo: Path) -> dict:
    found = collections.defaultdict(collections.Counter)
    for table, row in port_rows(dumper, repo):
        text = json.dumps(row, ensure_ascii=False, sort_keys=True, default=str)
        found[table][text.replace(str(repo), "<корень>")] += 1
    return found


def one(old: str, new: str, dumper: str, project: str) -> bool:
    name = Path(project).name
    work = Path(tempfile.mkdtemp(prefix="upgrade-"))
    try:
        copies = [work / kind / name for kind in ("fresh", "forward", "back")]
        for copy in copies:
            shutil.copytree(project, copy, ignore=OWN, symlinks=True)
        fresh = tables(dumper, copies[0]) if index(new, copies[0]) else None
        good = fresh is not None
        for title, copy, programs in (("обновление", copies[1], (old, new)), ("откат и возврат", copies[2], (new, old, new))):
            if not good or not all([index(program, copy) for program in programs]):
                print(f"{name}, {title}: команда index не выполнилась", flush=True)
                good = False
                continue
            got = tables(dumper, copy)
            wrong = [k for k in sorted(set(got) | set(fresh)) if got[k] != fresh[k]]
            rows = sum(sum(v.values()) for v in fresh.values())
            print(f"{name}, {title}: {'разница в ' + ', '.join(wrong) if wrong else f'совпало строк {rows}'}", flush=True)
            good = good and not wrong
        return good
    finally:
        shutil.rmtree(work, ignore_errors=True)


def main() -> int:
    if len(sys.argv) < 5:
        print(__doc__)
        return 1
    old, new, dumper = sys.argv[1:4]
    with ThreadPoolExecutor(3) as pool:
        good = list(pool.map(lambda project: one(old, new, dumper, project), sys.argv[4:]))
    return 0 if all(good) else 1


if __name__ == "__main__":
    sys.exit(main())
