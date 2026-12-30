#!/usr/bin/env python3
"""Копия конфигурации с испорченными модулями: сверка на синтаксических ошибках.

    python3 -I broken.py КОНФИГУРАЦИЯ НОВАЯ_ПАПКА
    bsl-indexer index НОВАЯ_ПАПКА
    python3 -I compare.py target/release/original target/release/port ПАПКА НОВАЯ_ПАПКА

В каждом модуле от одной до четырёх порч: строка удалена, повторена или оборвана, пропало
слово, вставлен лишний оператор. Набор порч при каждом запуске один и тот же.
"""
import os
import random
import shutil
import sys

EXTRA = ["КонецЕсли;", "Если А Тогда", "Для Каждого", "КонецЦикла", '"', "(", ")", "Попытка",
         "КонецПроцедуры", "Процедура Х(", ";", "#Если Сервер", "|"]


def spoil(lines, rnd):
    at = rnd.randrange(len(lines))
    words = lines[at].split(" ")
    how = rnd.randrange(5)
    if how == 0:
        del lines[at]
    elif how == 1:
        lines.insert(at, lines[at])
    elif how == 2:
        lines[at] = lines[at][:rnd.randrange(len(lines[at]) + 1)]
    elif how == 3:
        del words[rnd.randrange(len(words))]
        lines[at] = " ".join(words)
    else:
        lines.insert(at, rnd.choice(EXTRA))


def main():
    source, target = sys.argv[1:]
    rnd = random.Random(7)
    for folder, folders, files in os.walk(source):
        folders[:] = [name for name in folders if name not in (".git", ".code-index")]
        for name in files:
            if not name.endswith((".bsl", ".mdo", ".xml")):
                continue
            path = os.path.join(folder, name)
            copy = os.path.join(target, os.path.relpath(path, source))
            os.makedirs(os.path.dirname(copy), exist_ok=True)
            if not name.endswith(".bsl"):
                shutil.copyfile(path, copy)
                continue
            with open(path, encoding="utf-8-sig", newline="") as file:
                lines = file.read().split("\n")
            for _ in range(rnd.choice([1, 1, 2, 4])):
                if len(lines) > 2:
                    spoil(lines, rnd)
            with open(copy, "w", encoding="utf-8", newline="") as file:
                file.write("\n".join(lines))


main()
