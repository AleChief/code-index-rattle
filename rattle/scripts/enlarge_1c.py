#!/usr/bin/env python3
"""Большая конфигурация 1С из обычной: для проверки размеров, которых нет в открытых проектах.

    python3 rattle/scripts/enlarge_1c.py ВЫГРУЗКА КУДА КОПИЙ

ВЫГРУЗКА - папка с `Configuration.xml` (выгрузка Конфигуратора). В КУДА ложится одна конфигурация: исходные объекты и КОПИЙ их
двойников. У двойника имя с концом `К1`, `К2`, ..., свои идентификаторы, и все ссылки ведут на двойников: `CatalogRef.ВалютыК1`,
`ОбщегоНазначенияК1.Сообщить()`. Поэтому граф вызовов, связи и поиск растут как у настоящей большой конфигурации, а ответ по
исходному объекту обязан остаться прежним. Двоичные файлы (`Form.bin`, картинки) копируются как есть.
"""

import os
import re
import sys
from pathlib import Path

CHILD = re.compile(r"<(\w+)>([^<]+)</\1>")
WORD = re.compile(r"[^\W\d]\w*")
UUID = re.compile(r"\b([0-9a-f]{2})([0-9a-f]{6}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\b")
TEXT = {".xml", ".bsl", ".html", ".txt", ".json"}


def read(path: Path) -> str:
    return path.read_bytes().decode("utf-8", "surrogateescape")


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(text.encode("utf-8", "surrogateescape"))


def main() -> int:
    if len(sys.argv) != 4:
        print(__doc__)
        return 2
    source, target, copies = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3])
    if target.exists():
        print(f"{target} уже есть")
        return 2
    config = read(source / "Configuration.xml")
    start = config.index("<ChildObjects>") + len("<ChildObjects>")
    end = config.index("</ChildObjects>")
    children = [(kind, name) for kind, name in CHILD.findall(config[start:end]) if kind != "Language"]
    # Латинские имена бывают словами разметки (`Name`, `Type`): такие объекты не удваиваются.
    names = {name for _, name in children if not name.isascii()}

    added = []
    files = [Path(d) / f for d, _, found in os.walk(source) for f in sorted(found)]
    for number in range(copies + 1):
        end_of_name = f"К{number}" if number else ""

        def word(found: re.Match) -> str:
            return found[0] + end_of_name if found[0] in names else found[0]

        def identity(found: re.Match) -> str:
            return f"{(int(found[1], 16) + number) % 256:02x}{found[2]}"

        for path in files:
            parts = list(path.relative_to(source).parts)
            if number:
                # Своё имя есть у файлов объекта: `Catalogs/Валюты.xml`, `Catalogs/Валюты/...`.
                if len(parts) < 2:
                    continue
                stem, dot, extension = parts[1].partition(".")
                if stem not in names:
                    continue
                parts[1] = stem + end_of_name + dot + extension
            place = target.joinpath(*parts)
            if path.suffix.lower() in TEXT:
                text = read(path)
                if number:
                    text = WORD.sub(word, text)
                    if path.suffix.lower() == ".xml":
                        text = UUID.sub(identity, text)
                write(place, text)
            else:
                place.parent.mkdir(parents=True, exist_ok=True)
                place.write_bytes(path.read_bytes())
        if number:
            added += [f"\t\t\t<{kind}>{name}{end_of_name}</{kind}>\n" for kind, name in children if name in names]
    write(target / "Configuration.xml", config[:end].rstrip("\t") + "".join(added) + "\t\t" + config[end:])
    total = sum(len(found) for _, _, found in os.walk(target))
    print(f"объектов {len(children) + len(added)}, файлов {total}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
