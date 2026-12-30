#!/usr/bin/env python3
"""Проверка самого check-rules.py: каждая порча из списка обязана быть замечена, а нетронутое дерево — пройти.

Порча вносится во временную копию файлов, по одной.
"""

import importlib.util
import shutil
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("check_rules", HERE / "check-rules.py")
rules = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rules)

SERVER, PROVED, CODE = "crates/ci_mcp/BUILD.bazel", "crates/ci_proved/src/lib.rt", "crates/ci_xml/src/lib.rs"
FIELD = '    name = "ci_mcp",\n'


def field(text):
    return SERVER, FIELD, FIELD + f"    {text},\n"


def code(text):
    return CODE, None, "\n" + text + "\n"


# Название, файл, что заменить (None — дописать в конец), на что, что должно быть в сообщении.
SPOILED = {
    "доказательство отключено полем": (*field("proved = False"), "proved=False"),
    "доказательство отключено через словарь": (SERVER, FIELD, FIELD + '    **{"proved": False},\n', "не простая запись"),
    "словарь объявлен отдельно": (SERVER, None, '\nEXTRA = {"proved": False}\n', "не простая запись"),
    "часть модулей без доказательства": (*field('unproved = ["io-error"]'), "unproved="),
    "доказательство не входит в сборку": (*field("proves_on_build = False"), "proves_on_build=False"),
    "принята аксиома": (*field('axioms = ["Prim.Axiom.lem"]'), "axioms="),
    "подключён чужой код на C": (*field('cc_deps = ["//crates/ci_mcp:shim"]'), "cc_deps="),
    "цель не собирается вместе со всеми": (*field('tags = ["manual"]'), "tags="),
    "чужая зависимость": (SERVER, '    "//crates/ci_base",\n', '    "@other//crate",\n', "чужая зависимость @other//crate"),
    "правила взяты из другого файла": (SERVER, "@rattle//bazel:rules.bzl", "//:rules.bzl", "не простая запись"),
    "нет выпускной цели": (SERVER, 'name = "ci_mcp.o3"', 'name = "ci_mcp.fast"', "пропало: ci_mcp: rattle_binary(const_eval=True, name='ci_mcp.o3'"),
    "настройки bazel ослаблены": (".bazelrc", None, "\nbuild --nocheck\n", ".bazelrc"),
    "доказывается не всё": ("scripts/prove.sh", "//crates/...", "//crates/ci_proved", "scripts/prove.sh"),
    "другой смысл условий": ("crates/ci_proved/specs/Lib.antt", None, "\n", "specs/Lib.antt"),
    "условие удалено": (PROVED, "    ensures { result ≡ specs.starts source.now }\n", "", "пропало: ci_proved: line_starts"),
    "условие ослаблено": (PROVED, "start < next × next ≤ length bytes.now", "next ≤ length bytes.now", "take_number: ensures in_bounds"),
    "прибавлено требование": (PROVED, "    ensures { result ≡ specs.hex byte }", "    requires { byte < 1 }\n    ensures { result ≡ specs.hex byte }", "requires"),
    "функция не обязана завершаться": (PROVED, "#![total]\n", "", "пропало: ci_proved: #![total]"),
    "принято без доказательства": ("crates/ci_proved/proofs/Lib.antt", None, "\naxiom easy : ⊥\n", "axiom"),
    "unsafe между двумя строками": (*code('pub fn peek(p: *const u8) -> (&\'static str, u8, &\'static str) {\n    ("a", unsafe { *p }, "b")\n}'), "unsafe"),
    "unsafe после кавычки-символа": (*code("pub fn peek(p: *const u8) -> (char, u8) {\n    ('\"', unsafe { *p })\n}"), "unsafe"),
    "unsafe после комментария с кавычкой": (*code('/* " */ pub unsafe fn peek() {} // "'), "unsafe"),
    "unsafe после сырой строки": (*code('pub const A: &str = r#"\\"#; pub unsafe fn peek() {} // "'), "unsafe"),
    "чужая функция": (*code('extern "C" {\n    fn abs(x: i32) -> i32;\n}'), "FFI"),
    "код из другого места": (*code('include!("../../other.rs");'), "код из другого места"),
    "код мимо Rattle": (*code("#[cfg(not(rattle))]\npub fn other() {}"), "только для одного из компиляторов"),
    "cargo проверяет не тот код": ("crates/ci_xml/Cargo.toml", None, '\n[lib]\npath = "rust/lib.rs"\n', "нет в образце: ci_xml: cargo собирает rust/lib.rs"),
    "условие не полностью": (*code("#[partial]\npub fn other() {}"), "ослабленное условие"),
    "внешний крейт": ("crates/ci_xml/Cargo.toml", None, '\n[target."cfg(unix)".dependencies]\nlibc = "0.2"\n', "внешний крейт"),
}
# Слова в строках и комментариях ничего не нарушают.
HARMLESS = code('/// unsafe extern "C"\n/* unsafe /* todo!() */ async fn */\npub const WORDS: [&str; 2] = ["unsafe {", r#"extern "C" asm!"#];')


def spoil(root, name, old, new):
    path = root / name
    text = path.read_text(encoding="utf-8")
    assert old is None or old in text, f"образец устарел: в {name} нет {old!r}"
    path.write_text(text + new if old is None else text.replace(old, new, 1), encoding="utf-8")
    return path, text


def main():
    missed = []
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder) / "rattle"
        shutil.copytree(rules.PORT, root, ignore=shutil.ignore_patterns("target", "bazel-*", "compare", "oracle", "tests", "build", "user.bazelrc"))
        clean = rules.check(root)
        if clean:
            missed.append("нетронутое дерево не прошло: " + "; ".join(clean[:3]))
        path, text = spoil(root, *HARMLESS)
        if rules.check(root):
            missed.append("слова в строках и комментариях приняты за код")
        path.write_text(text, encoding="utf-8")
        for title, (name, old, new, message) in SPOILED.items():
            path, text = spoil(root, name, old, new)
            if not any(message in line for line in rules.check(root)):
                missed.append(title)
            path.write_text(text, encoding="utf-8")
        shutil.rmtree(root / "crates/ci_words/src")
        (root / "crates/ci_words/BUILD.bazel").unlink()
        if not any("нет BUILD.bazel" in line for line in rules.check(root)):
            missed.append("крейт без BUILD.bazel")
    print("\n".join("НЕ ЗАМЕЧЕНО: " + line for line in missed) or f"Замечены все порчи: {len(SPOILED) + 1}.")
    return 1 if missed else 0


sys.exit(main())
