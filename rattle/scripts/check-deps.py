#!/usr/bin/env python3
"""Зависимости крейтов порта записаны трижды, и все записи сходятся.

    check-deps.py

- `Cargo.toml` и `BUILD.bazel` одного крейта называют одни и те же крейты: иначе cargo собирает, а Rattle нет;
- `Cargo.lock` сверок (`compare/`, `oracle/`) знает нынешние зависимости крейтов порта: иначе сборка с `--locked` отказывает.

Сеть не нужна. Код 0 или 1."""
import re
import sys
import tomllib
from pathlib import Path

PORT = Path(__file__).resolve().parent.parent


def wanted(crate):
    """Крейты порта, которые нужны самому крейту, без тестовых."""
    table = tomllib.loads((crate / "Cargo.toml").read_text(encoding="utf-8")).get("dependencies", {})
    return {name for name, value in table.items() if isinstance(value, dict) and "path" in value}


def main():
    crates = {path.parent.name: wanted(path.parent) for path in sorted(PORT.glob("crates/*/Cargo.toml"))}
    found = []
    for name, names in crates.items():
        # Тесты в BUILD.bazel не перечислены: Rattle собирает только сами крейты и программы.
        build = re.sub(r"#[^\n]*", "", (PORT / "crates" / name / "BUILD.bazel").read_text(encoding="utf-8"))
        there = set(re.findall(r'"//crates/(\w+)"', build)) - {name}
        if there != names:
            found.append(f"crates/{name}: только в Cargo.toml {sorted(names - there)}, только в BUILD.bazel {sorted(there - names)}")
    locks = sorted([*PORT.glob("compare/**/Cargo.lock"), *PORT.glob("oracle/Cargo.lock")])
    for path in locks:
        for package in tomllib.loads(path.read_text(encoding="utf-8")).get("package", []):
            name = package["name"]
            if name not in crates or "source" in package:
                continue
            there = {word.split()[0] for word in package.get("dependencies", [])}
            if there != crates[name]:
                found.append(f"{path.relative_to(PORT)}: у {name} записано {sorted(there)}, а нужно {sorted(crates[name])}")
    print("\n".join(found) or f"Зависимости сходятся: крейтов {len(crates)}, файлов Cargo.lock {len(locks)}.")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
