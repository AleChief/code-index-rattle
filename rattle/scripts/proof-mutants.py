#!/usr/bin/env python3
"""proof-mutants.py ДЕРЕВО ФАЙЛ...: проверяет, что контракты ci_proved не пустые.

Каждый ФАЙЛ (crates/ci_proved/mutants/*.txt) — нарочные ошибки в src/lib.rt. Ошибка — блок из трёх частей:
строка `== имя`, строки исходного текста до строки `->`, строки замены до следующей `==` или конца файла.
Исходный текст должен встречаться в src/lib.rt ровно один раз. Сценарий по одной вносит ошибки в копию порта
ДЕРЕВО (не в рабочую: сборка с доказательствами идёт в ней), собирает ci_proved и требует, чтобы сборка
отклонила каждую. После каждой ошибки файл возвращается. Код возврата 0 — отклонены все.

Нужны RATTLE и bazel, как для scripts/prove.sh.
"""
import subprocess
import sys
from pathlib import Path


def mutants(path):
    out, name, old, new, side = [], None, [], [], None
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("== "):
            if name:
                out.append((name, "\n".join(old), "\n".join(new)))
            name, old, new, side = line[3:].strip(), [], [], "old"
        elif line == "->" and side == "old":
            side = "new"
        elif side == "old":
            old.append(line)
        elif side == "new":
            new.append(line)
    if name:
        out.append((name, "\n".join(old), "\n".join(new)))
    return out


def main():
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    tree = Path(sys.argv[1]).resolve()
    source = tree / "crates/ci_proved/src/lib.rt"
    clean = source.read_text(encoding="utf-8")
    failed = []
    total = 0
    for file in sys.argv[2:]:
        for name, old, new in mutants(Path(file)):
            total += 1
            if clean.count(old) != 1:
                failed.append(f"{name}: исходный текст встречается {clean.count(old)} раз")
                continue
            source.write_text(clean.replace(old, new), encoding="utf-8")
            try:
                run = subprocess.run([str(tree / "scripts/prove.sh"), "//crates/ci_proved"], cwd=tree,
                                     capture_output=True, text=True)
            finally:
                source.write_text(clean, encoding="utf-8")
            first = next((l for l in (run.stdout + run.stderr).splitlines() if l.startswith("error")), "")
            if run.returncode == 0:
                failed.append(f"{name}: сборка прошла")
                print(f"ПРОШЛА  {name}", flush=True)
            else:
                print(f"отклонена  {name}: {first[:150]}", flush=True)
    print(f"ошибок {total}, отклонено {total - len(failed)}")
    for line in failed:
        print("  " + line)
    sys.exit(1 if failed else 0)


main()
