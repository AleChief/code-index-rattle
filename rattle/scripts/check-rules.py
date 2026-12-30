#!/usr/bin/env python3
"""Запреты из PORTING.md, которые обычный rustc не заметит, и всё, от чего зависит слово «доказано».

    check-rules.py            сверить дерево с правилами и с образцом scripts/proof-sample.txt
    check-rules.py --update   переписать образец, если цель, поле или условие изменены намеренно

В образце — цели Rattle со всеми их полями, условия доказанных функций, крейты, у которых cargo собирает другой код, и суммы
файлов, которые задают смысл этих условий и сборку. Поля сверяются, а не ищутся по списку плохих: способов отключить доказательство в правилах Rattle
больше, чем можно перечислить. Проверку проверяет test-check-rules.py.
"""

import ast
import functools
import hashlib
import re
import sys
import tomllib
from pathlib import Path

PORT = Path(__file__).resolve().parent.parent
SAMPLE = "scripts/proof-sample.txt"
# Обычный код порта. Ищется в тексте без комментариев и содержимого строк.
FORBIDDEN = {
    "unsafe": r"\bunsafe\b",
    "FFI": r"\bextern\s*\"",
    "код из другого места": r"\binclude(_str|_bytes)?\s*!|#!?\[\s*path\b",
    "код только для одного из компиляторов, тесты — в tests/": r"#!?\[\s*cfg",
    "static mut, asm! или union": r"\bstatic\s+mut\b|\b(global_|naked_)?asm\s*!|\bunion\s+[A-Z]",
    "async": r"\basync\s+(fn|move|\{)|\.await\b",
    "незаконченный код": r"\b(todo|unimplemented)\s*!",
    "нет в std Rattle": r"\bprocess::Command\b|\bcatch_unwind\b",
    "ослабленное условие": r"#!?\[\s*(partial|unconfined)\b",
}
TOKEN = re.compile(
    r"""//[^\n]*|/\*|\b(?:br|cr|r)(\#*)".*?"\1|"(?:[^"\\]|\\.)*"|'(?:[^'\\\n]|\\[^\n][^'\n]*)'""", re.S)
CLAUSE = re.compile(r"\n[ \t]*(requires|ensures|panics_only_if)\b[ \t]*(\w*)[ \t]*(?=\{)")
FUNCTION = re.compile(r"\n[ \t]*(?:pub(?:\(\w+\))? )?fn (\w+)")


def bare(text):
    """Код без комментариев и содержимого строк; переводы строк остаются на местах."""
    out, at = [], 0
    while found := TOKEN.search(text, at):
        out.append(text[at:found.start()])
        end = found.end()
        if found[0] == "/*":  # комментарии Rust вкладываются
            depth, end = 1, found.end()
            while depth and (mark := re.compile(r"/\*|\*/").search(text, end)):
                depth, end = depth + (1 if mark[0] == "/*" else -1), mark.end()
            if depth:
                end = len(text)
        gone = text[found.start():end]
        out.append(" " + "\n" * gone.count("\n") if gone[0] == "/" else '"' + "\n" * gone.count("\n") + '"')
        at = end
    return "".join(out) + text[at:]


@functools.cache
def forbidden(text):
    code = bare(text)
    return [(code.count("\n", 0, hit.start()) + 1, title) for title, pattern in FORBIDDEN.items() for hit in re.finditer(pattern, code)]


def one_line(text):
    return " ".join(text.split())


def closing(text, at):
    depth = 0
    for i in range(at, len(text)):
        depth += {"{": 1, "}": -1}.get(text[i], 0)
        if depth == 0:
            return i + 1
    return len(text)


def targets(path, name):
    """Цели BUILD.bazel по одной на строку. Всё, что не простой вызов с простыми полями, — ошибка."""
    lines, wrong = [], []
    try:
        tree = ast.parse(path.read_text(encoding="utf-8"))
    except SyntaxError as error:
        return [], [f"{path.name}: не разобран: {error}"]
    known = {}
    for node in tree.body:
        text = one_line(ast.unparse(node))
        call = node.value if isinstance(node, ast.Expr) and isinstance(node.value, ast.Call) else None
        if isinstance(node, ast.Assign) and text.startswith("DEPS = [") and isinstance(node.value, ast.List):
            known["DEPS"] = node.value
        elif re.fullmatch(r"load\('@rattle//bazel:rules\.bzl'(, 'rattle_(binary|library)')+\)", text):
            continue
        elif call and isinstance(call.func, ast.Name) and not call.args and all(word.arg for word in call.keywords):
            fields = []
            for word in call.keywords:
                if word.arg != "deps":
                    fields.append(f"{word.arg}={one_line(ast.unparse(word.value))}")
                    continue
                value = known.get(word.value.id) if isinstance(word.value, ast.Name) else word.value
                names = [item.value for item in value.elts if isinstance(item, ast.Constant)] if isinstance(value, ast.List) else None
                if names is None or len(names) != len(value.elts):
                    wrong.append(f"{path.name}: deps — не простой список")
                    continue
                for below in names:
                    if not re.fullmatch(r"//crates/ci_\w+|@rattle//library/std|:" + name, below):
                        wrong.append(f"{path.name}: чужая зависимость {below}")
            lines.append(f"{call.func.id}({', '.join(sorted(fields))})")
        else:
            wrong.append(f"{path.name}: не простая запись: {text[:100]}")
    return lines, wrong


def contracts(path):
    """Условия каждой функции из .rt и отметки всего крейта."""
    text = "\n" + path.read_text(encoding="utf-8")
    lines = [one_line(mark) for mark in re.findall(r"\n(#!\[[^\n]*\])", text)]
    starts = [found.start() for found in FUNCTION.finditer(text)] + [len(text)]
    for start, end in zip(starts, starts[1:]):
        body = text[start:end]
        name = FUNCTION.match(body)[1]
        lines += [f"{name}: {found[1]} {found[2]}{' ' if found[2] else ''}{one_line(body[found.end():closing(body, found.end())])}"
                  for found in CLAUSE.finditer(body)]
    return lines


def other_code(manifest):
    """Файлы, которые cargo собирает вместо читаемых Rattle: тесты под rustc о боевом коде тогда ничего не говорят."""
    made = [manifest.get("lib", {}), *manifest.get("bin", [])]
    return [target["path"] for target in made if target.get("path", "src/main.rs") not in ("src/lib.rs", "src/main.rs")]


def crates(root):
    return sorted(path for path in (root / "crates").iterdir() if path.is_dir())


def sample(root):
    """Образец по дереву и ошибки, при которых образец составить нельзя."""
    lines, wrong = [], []
    for crate in crates(root):
        build = crate / "BUILD.bazel"
        if not build.exists():
            wrong.append(f"{crate.name}: нет BUILD.bazel, крейт не доказывается")
            continue
        made, bad = targets(build, crate.name)
        lines += [f"{crate.name}: {line}" for line in made]
        wrong += [f"{crate.name}: {line}" for line in bad]
        lines += [f"{crate.name}: cargo собирает {path}" for path in other_code(tomllib.loads((crate / "Cargo.toml").read_text(encoding="utf-8")))]
        for source in sorted(crate.glob("src/**/*.rt")):
            lines += [f"{crate.name}: {line}" for line in contracts(source)]
    # Смысл условий и настройки сборки: их текст читает человек, здесь только сумма.
    others = [*root.glob("crates/*/specs/**/*.antt"), *root.glob("**/*.bzl"), *root.glob("**/BUILD"), *root.glob("**/BUILD.bazel"),
              root / ".bazelrc", root / ".bazelversion", root / ".bazelignore", root / "MODULE.bazel",
              root / "scripts/prove.sh", root / "scripts/env.sh", root / "scripts/rattle-commit"]
    skipped = {crate / "BUILD.bazel" for crate in crates(root)}
    for path in sorted(set(others) - skipped):
        relative = path.relative_to(root)
        if path.is_file() and not {"target", "bazel-bin", "bazel-out", "bazel-rattle", "bazel-testlogs"} & set(relative.parts):
            lines.append(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {relative}")
    return lines, wrong


def external(table, where):
    """Зависимости не по пути: в Rattle нет реестра пакетов."""
    found = []
    for key, value in table.items():
        if key.endswith("dependencies") and isinstance(value, dict):
            found += [f"{where}: {name}" for name, source in value.items() if not (isinstance(source, dict) and set(source) == {"path"})]
        elif isinstance(value, dict):
            found += external(value, where)
    return found


def violations(root):
    found = []
    for crate in crates(root):
        for path in sorted([*crate.glob("src/**/*.rs"), *crate.glob("src/**/*.rt"), *crate.glob("rust/**/*.rs")]):
            found += [f"{path.relative_to(root)}:{line}: {title}" for line, title in forbidden(path.read_text(encoding="utf-8"))]
        for path in sorted(crate.glob("**/*.antt")):
            words = re.findall(r"\b(?:axiom|sorry|admit)\b", path.read_text(encoding="utf-8"))
            found += [f"{path.relative_to(root)}: принято без доказательства: {word}" for word in words]
        if (crate / "build.rs").exists():
            found.append(f"{crate.name}: build.rs")
        found += external(tomllib.loads((crate / "Cargo.toml").read_text(encoding="utf-8")), f"{crate.name}: внешний крейт")
    return found


def check(root):
    lines, found = sample(root)
    found += violations(root)
    kept = [line for line in (root / SAMPLE).read_text(encoding="utf-8").splitlines() if line and not line.startswith("#")]
    found += [f"{SAMPLE}: пропало: {line}" for line in kept if line not in lines]
    found += [f"{SAMPLE}: нет в образце: {line}" for line in lines if line not in kept]
    return found


HEADER = """# Что собирает и доказывает Rattle: цели с полями, условия доказанных функций, крейты, где cargo собирает другой код, суммы файлов сборки и
# словаря условий.
# Файл делает scripts/check-rules.py --update, сверяет он же. Каждая новая строка здесь — решение, а не формальность:
# меньше условий или другое поле цели значит, что доказано меньше.
"""


def main():
    if sys.argv[1:] == ["--update"]:
        (PORT / SAMPLE).write_text(HEADER + "\n".join(sample(PORT)[0]) + "\n", encoding="utf-8")
    found = check(PORT)
    print("\n".join(found) or f"Запреты соблюдены, проверено крейтов: {len(crates(PORT))}.")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
