#!/usr/bin/env python3
"""Сверка командной строки: одни и те же команды у оригинала и порта над одинаковыми папками.

    python3 -I rattle/compare/ci_mcp/cli.py ОРИГИНАЛ ПОРТ РАБОЧАЯ_ПАПКА

Сравниваются код выхода, stdout и stderr. Перед сравнением убираются время, номера записей базы,
папка стороны, строки INFO и ход работы, имя программы заменяется на общее. Справка сверяется отдельно, глазами."""

import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

FILES = {
    "src/app.py": 'import os\nfrom lib import tool as t\n\nLIMIT = 5\n\n\nclass Service(Base):\n    """Служба."""\n\n'
                  "    def run(self, name: str) -> str:\n        return helper(name)\n\n\ndef helper(value):\n"
                  '    # TODO: "кавычки" и [скобки]\n    return os.path.join("a", value)\n\n\nasync def other():\n    helper(1)\n    self.x.run()\n',
    "src/lib.rs": "use std::io;\n\npub struct Tool {\n    a: u8,\n}\n\nimpl Tool {\n    fn helper(&self) -> u8 {\n        self.a\n    }\n}\n",
    "Модуль.bsl": "Перем Счёт;\n\nПроцедура Записать(Отказ) Экспорт\n\tПроверить(Отказ);\nКонецПроцедуры\n\nФункция Проверить(Отказ)\n\tВозврат 1;\nКонецФункции\n",
    "README.md": "# Readme\n\nhelper text, помощь и текст\n",
    "docs/empty.txt": "", "docs/win.txt": "a\r\nhelper\r\n", "bin.dat": "\0\1", "broken.py": "def (:\n",
}

COMMANDS = [
    # Разбор строки
    [], ["nope"], ["ind"], ["--nope"], ["help", "nope"], ["index", "--nope"], ["index", ".", "x"], ["index", "--path"], ["index", "--force=1"],
    ["stats", "x"], ["stats", "--path", "a", "--path", "b"], ["query"], ["query", "a", "b"], ["daemon"], ["daemon", "nope"], ["daemon", "run", "x"],
    ["daemon", "status", "--nope"], ["serve", "--transport"], ["serve", "--port", "x"], ["serve", "--port", "70000"], ["serve", "--port", "-1"],
    ["serve", "x"], ["serve", "-x"], ["search-text"], ["search-text", "a", "--limit", "x"], ["search-text", "a", "--limit", "-5"], ["get-function"],
    ["grep-body", "--limit"], ["get-imports", "--file-id", "x"], ["init", "x"], ["clean", "x"], ["-V"], ["--version"], ["serve", "-V"],
    # До индексации
    ["stats"], ["query", "helper"], ["clean"], ["stats", "--path", "none"], ["index", "none"], ["index", "README.md"],
    # Индексация
    ["index", "."], ["index"], ["index", "--path", "."], ["index", ".", "--path", "src"], ["index", "--force"], ["index", ".", "-f"],
    ["stats"], ["stats", "--json"], ["clean"], ["!rm", "src/lib.rs"], ["clean"], ["stats", "--json"], ["init"], ["init"], ["init", "--path", "src"], ["!cat", ".code-index/config.json"],
    # Поиск
    ["query", "helper"], ["query", "Service"], ["query", "LIMIT"], ["query", "os"], ["query", "zzz"], ["query", ""], ["query", "записать"], ["query", "Записать"], ["query", "helper", "--json"],
    ["query", "helper", "--language", "python"], ["query", "helper", "--language", "rust"], ["query", "--path", ".", "Service", "--json"], ["query", "zzz", "--json"],
    ["search-function", "helper"], ["search-function", "записать"], ["search-function", "zzz"], ["search-function", "helper", "--limit", "1"], ["search-function", "helper", "--limit", "0"],
    ["search-function", "run", "--language", "python"], ["search-function", '"'], ["search-function", ""], ["search-class", "Service"], ["search-class", "служба"], ["search-class", "zzz"],
    ["get-function", "helper"], ["get-function", "zzz"], ["get-function", "Записать"], ["get-function", "записать"], ["get-class", "Service"], ["get-class", "zzz"],
    ["get-callers", "helper"], ["get-callers", "Проверить"], ["get-callers", "проверить"], ["get-callers", "zzz"], ["get-callers", "helper", "--language", "bsl"], ["get-callees", "run"], ["get-callees", "other"], ["get-callees", "Записать"],
    ["get-callees", "zzz"], ["get-imports", "--module", "os"], ["get-imports", "--module", "lib"], ["get-imports", "--module", "zzz"], ["get-imports"], ["get-imports", "--module", "os", "--language", "python"],
    ["get-file-summary", "src/app.py"], ["get-file-summary", "Модуль.bsl"], ["get-file-summary", "README.md"], ["get-file-summary", "none.py"], ["get-file-summary", "./src/app.py"],
    ["search-text", "helper"], ["search-text", "помощь"], ["search-text", "zzz"], ["search-text", "helper", "--limit", "1"], ["search-text", ""],
    ["grep-body", "--pattern", "helper"], ["grep-body", "--regex", "hel+per"], ["grep-body", "--regex", "("], ["grep-body"], ["grep-body", "--pattern", "zzz"], ["grep-body", "--pattern", "return", "--language", "rust"],
    ["grep-body", "--pattern", "self.x", "--limit", "1"], ["grep-body", "--pattern", "helper", "--regex", "x"], ["grep-body", "--pattern", ""],
    # Правки
    ["!write", "src/app.py", "def changed():\n    pass\n"], ["index"], ["get-function", "changed"], ["get-function", "helper"], ["!rm", "README.md"], ["index"], ["stats", "--json"],
    ["!write", ".code-index/config.json", "{"], ["index"], ["stats"], ["query", "changed"], ["clean"], ["init"],
    ["!write", ".code-index/config.json", '{"max_code_file_size_bytes": "x"}'], ["index"], ["!write", ".code-index/config.json", "[]"], ["index"], ["!write", ".code-index/config.json", '{"exclude_dirs":["src"]}'], ["index"], ["stats", "--json"],
    ["serve", "--transport", "ftp", "--path", "a=."], ["serve", "--path", "a=.", "--path", "a=."],
    # Демона нет
    ["daemon", "status"], ["daemon", "status", "--json"], ["daemon", "reload"], ["daemon", "stop"],
]


def plain(text, side):
    text = text.replace(str(side), "$DIR")
    text = re.sub(r"\b(code-index|bsl-indexer|ci_mcp)\b", "PROGRAM", text)
    text = re.sub(r"PROGRAM \d+\.\d+\.\d+", "PROGRAM VERSION", text)
    text = re.sub(r"\d{4}-\d\d-\d\d[T ][\d:.]+(Z|\+00:00)?", "TIME", text)
    text = re.sub(r"\d+(\.\d+)? ?(мс|с|ms|s)\b", "N TIME", text)
    text = re.sub(r"(ядро|extras|сброс на диск) \d+", r"\1 N", text)
    text = re.sub(r'("(?:id|file_id|db_size_bytes|size_bytes|indexed_at|mtime)": ?)("[^"]*"|\d+)', r"\1N", text)
    text = re.sub(r"\(file_id=\d+\)", "(file_id=N)", text)
    text = re.sub(r"/index\.(db|rattle)\b", "/INDEX", text)
    text = re.sub(r"\x1b\[[\d;]*m", "", text)
    # Журнал и ход работы у программ разные.
    lines = [line for line in text.splitlines() if not re.match(r"TIME +INFO |\[storage\]|  этап \d", line)]
    return "\n".join(lines)


def run(program, side, command):
    folder = side / "r"
    if command and command[0].startswith("!"):
        if command[0] == "!write":
            (folder / command[1]).write_text(command[2])
        elif command[0] == "!rm":
            (folder / command[1]).unlink()
        else:
            return json.loads((folder / command[1]).read_text())
        return None
    env = dict(os.environ, CODE_INDEX_HOME=str(side / "home"), HOME=str(side / "home"), LANG="C.UTF-8")
    done = subprocess.run([program, *command], cwd=folder, env=env, capture_output=True, stdin=subprocess.DEVNULL, timeout=60)
    out, err = done.stdout.decode("utf-8", "replace"), done.stderr.decode("utf-8", "replace")
    return done.returncode, plain(out, side), plain(err, side)


def main():
    work = Path(sys.argv[3]).resolve()
    sides = []
    for name, program in (("orig", sys.argv[1]), ("port", sys.argv[2])):
        side = work / name
        shutil.rmtree(side, ignore_errors=True)
        (side / "home").mkdir(parents=True)
        for path, text in FILES.items():
            file = side / "r" / path
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(text)
            os.utime(file, (1_700_000_000, 1_700_000_000))
        sides.append((program, side))
    same, other = 0, []
    for command in COMMANDS:
        left, right = (run(program, side, command) for program, side in sides)
        if left == right:
            same += left is not None
            continue
        other.append(" ".join(command))
        print("РАЗНИЦА", command)
        if isinstance(left, tuple):
            for title, was, now in zip(("код", "stdout", "stderr"), left, right):
                if was != now:
                    for name, value in (("оригинал", was), ("порт", now)):
                        print(f"  {title}, {name}:\n    " + str(value).replace("\n", "\n    "))
        else:
            print(f"  оригинал: {left}\n  порт:     {right}")
    print(f"совпало {same}, различий {len(other)}")


if __name__ == "__main__":
    main()
