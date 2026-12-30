#!/usr/bin/env python3
"""Отличия от оригинала, о которых мы знаем, вместе с ответами обеих программ.

    known.py СПИСОК ВЫВОД...            сверить отличия в выводе сценариев со списком
    known.py --update СПИСОК ВЫВОД...   записать их в список

Отличие в выводе — строка «РАЗНИЦА …» или «! …» и строки с отступом за ней. Сверяется всё целиком: по одному имени
случая не видно, что порт стал отвечать на него иначе. Новое, пропавшее и изменившееся отличие — ошибка."""

import difflib
import sys
from pathlib import Path

HEADER = "# Известные отличия порта от оригинала. Пишет compare/known.py --update, причины — в DIFFERENCES.md крейтов.\n"


def blocks(path):
    kept, inside = [], False
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith(("РАЗНИЦА ", "! ")):
            inside = True
            line = f"{path.stem}: {line}"
        elif not line.startswith(" "):
            inside = False
        if inside:
            kept.append(line.rstrip())
    return kept


def main():
    words = [word for word in sys.argv[1:] if word != "--update"]
    known, seen = Path(words[0]), [line for word in words[1:] for line in blocks(Path(word))]
    if "--update" in sys.argv:
        known.write_text(HEADER + "\n".join(seen) + "\n", encoding="utf-8")
    listed = known.read_text(encoding="utf-8").splitlines()[1:]
    changed = list(difflib.unified_diff(listed, seen, "известно", "сейчас", lineterm="", n=2))
    print("\n".join(changed) if changed else "Новых отличий от оригинала нет.")
    return 1 if changed else 0


if __name__ == "__main__":
    sys.exit(main())
