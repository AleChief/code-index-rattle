#!/usr/bin/env python3
"""plain-rust.py [--check] КРЕЙТ: делает crates/КРЕЙТ/rust/lib.rs из src/lib.rt — тот же код без условий.

Условия понимает только Rattle, а порт должен собираться и обычным cargo. Убираются `requires`, `ensures`, `ghost`,
`prove!` и отметки вроде #[total]; остальное переносится знак в знак. --check только сверяет, его запускает CI.
"""
import re
import sys
from pathlib import Path


def closing(text, at):
    """Место за скобкой, парной той, что стоит в at."""
    depth = 0
    for i in range(at, len(text)):
        depth += {"{": 1, "}": -1}.get(text[i], 0)
        if depth == 0:
            return i + 1
    raise SystemExit("нет парной скобки: " + text[at:at + 60])


def plain(text):
    text = re.sub(r"^#!?\[(total|never_panics|partial|unconfined|targets\([^\n]*\))\]\n", "", text, flags=re.M)
    clause = re.compile(r"\n[ \t]*(?:requires|ensures|panics_only_if|ghost)\b[ \t]*\w*[ \t]*(?=\{)|\n[ \t]*prove![ \t]*(?=\{)")
    while found := clause.search(text):
        end = closing(text, found.end())
        if text[end:end + 1] == ";":
            end += 1
        text = text[:found.start()] + text[end:]
    text = re.sub(r"(\nfn [^{;]*|\npub fn [^{;]*)\n\{", r"\1 {", text)
    return "// Сделано scripts/plain-rust.py из src/lib.rt, правьте его.\n\n" + text.lstrip("\n")


def main():
    check = "--check" in sys.argv
    for name in [a for a in sys.argv[1:] if a != "--check"]:
        crate = Path(__file__).resolve().parent.parent / "crates" / name
        made, target = plain((crate / "src/lib.rt").read_text(encoding="utf-8")), crate / "rust/lib.rs"
        if not check:
            target.write_text(made, encoding="utf-8")
        elif not target.exists() or target.read_text(encoding="utf-8") != made:
            raise SystemExit(f"{target} отстал от src/lib.rt: запустите scripts/plain-rust.py {name}")


main()
