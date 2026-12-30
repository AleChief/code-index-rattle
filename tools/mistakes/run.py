#!/usr/bin/env python3
"""run.py original|port ДОЛЯ/ДОЛЕЙ ФАЙЛ: вносит нарочные ошибки по одной и смотрит, заметят ли их тесты и карта.

original - ошибки из original.txt в исходниках основы на Rust, port - ошибки из rattle/crates/ci_proved/mutants в сервере, собранном
обычным cargo. Нулевая ошибка в каждой доле - код без изменений, с ней сравнивает table.py. Строка ФАЙЛА - одна ошибка в JSON.
"""
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
RT, PLAIN = ROOT / "rattle/crates/ci_proved/src/lib.rt", ROOT / "rattle/crates/ci_proved/rust/lib.rs"
TESTS = {"original": ["cargo", "nextest", "run", "--workspace", "--all-features", "--no-fail-fast", "--retries", "1"],
         "port": ["cargo", "test", "--workspace", "--release", "--locked", "--no-fail-fast"]}
FAILED = {"original": re.compile(r"^\s*TRY 2 (?!PASS|SLOW)[A-Z]\w* \[[^]]*\] +(?:\([^)]*\) +)?(.+)$", re.M), "port": re.compile(r"^test (.+) \.\.\. FAILED$", re.M)}


def blocks(text):
    """[(имя, файл или None, было, стало)]"""
    for part in re.split(r"(?m)^== ", text)[1:]:
        name, body = part.split("\n", 1)
        file = None
        if body.startswith("@@ "):
            file, body = body[3:].split("\n", 1)
        old, new = body.split("\n->\n", 1)
        yield name.strip(), file, old, new.rstrip("\n")


def mistakes(side):
    if side == "original":
        return list(blocks((HERE / "original.txt").read_text(encoding="utf-8")))
    return [b for f in sorted((ROOT / "rattle/crates/ci_proved/mutants").glob("*.txt")) for b in blocks(f.read_text(encoding="utf-8"))]


def run(command, cwd, limit):
    """Код возврата и вывод; None - не уложилось в срок."""
    log = ROOT / "mistake.log"
    with log.open("wb") as out:
        child = subprocess.Popen(command, cwd=cwd, stdout=out, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            code = child.wait(limit)
        except subprocess.TimeoutExpired:
            os.killpg(child.pid, signal.SIGTERM)  # nextest сам остановит тесты, у них свои группы
            time.sleep(20)
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGKILL)
            child.wait()
            code = None
    return code, log.read_text(encoding="utf-8", errors="replace")


def check(side):
    code, text = run(TESTS[side], ROOT / ("rattle" if side == "port" else "."), 2400)
    text = re.sub("\x1b\\[[0-9;]*m", "", text)
    broken = sorted({re.sub(r"\s+", " ", n).strip() for n in FAILED[side].findall(text)})
    if "could not compile" in text:
        return {"build": "не собралось", "tail": text[-1500:]}
    out = {"tests": broken, "code": code}
    if code is None:
        broken.append("тесты не закончились за 40 минут")
    elif code and not broken:
        broken.append("тесты прервались")
        out["tail"] = text[-1500:]
    if side == "original":
        binary, build = "target/release/bsl-indexer", [["cargo", "build", "--release", "-p", "bsl-indexer", "--features", "enrichment"]]
    else:
        binary, build = "rattle/target/release/ci_mcp", [["cargo", "build", "--release", "--locked", "--manifest-path", m] + p
                                                        for m, p in (("rattle/Cargo.toml", ["-p", "ci_mcp"]), ("rattle/compare/map_dump/Cargo.toml", []))]
    for command in build:
        code, text = run(command, ROOT, 2400)
        if code:
            return {**out, "build": "не собралось", "tail": text[-1500:]}
    folder = ROOT / "mistake-map"
    shutil.rmtree(folder, ignore_errors=True)
    code, text = run([sys.executable, "tools/map/scan.py", "--binary", binary, "--source", "rattle" if side == "port" else ".", "--baseline", "no",
                      "--out", str(folder), "--no-map"], ROOT, 1500)
    reports = list(folder.glob("*/report.json"))
    if code is None or not reports:
        return {**out, "map": ["карта не построена"], "map_code": code, "tail": text[-1500:]}
    checks = json.loads(reports[0].read_text(encoding="utf-8"))["checks"]
    return {**out, "map": sorted(c["id"] for c in checks if c["status"] == "fail"), "map_total": len(checks), "map_code": code}


def main():
    side, share, target = sys.argv[1:]
    number, shares = map(int, share.split("/"))
    todo = [("без ошибки", None, "", "")] + mistakes(side)[number::shares]
    for name, file, old, new in todo:
        path = RT if side == "port" else ROOT / (file or "Cargo.toml")
        clean, plain = path.read_text(encoding="utf-8"), PLAIN.read_text(encoding="utf-8")
        began = time.time()
        try:
            if old and clean.count(old) != 1:
                row = {"build": f"исходный текст встречается {clean.count(old)} раз"}
            else:
                if old:
                    path.write_text(clean.replace(old, new), encoding="utf-8")
                    if side == "port":
                        subprocess.run([sys.executable, "rattle/scripts/plain-rust.py", "ci_proved"], cwd=ROOT, check=True)
                same = old and side == "port" and PLAIN.read_text(encoding="utf-8") == plain
                row = {"build": "меняется только условие"} if same else check(side)
        finally:
            if old:
                path.write_text(clean, encoding="utf-8")
                PLAIN.write_text(plain, encoding="utf-8")
        row = {"side": side, "name": name, "share": number, **row, "seconds": round(time.time() - began)}
        with open(target, "a", encoding="utf-8") as out:
            out.write(json.dumps(row, ensure_ascii=False) + "\n")
        print(json.dumps({**row, "tests": row.get("tests", [])[:8], "map": row.get("map", [])[:8]}, ensure_ascii=False), flush=True)


main()
