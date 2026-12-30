#!/usr/bin/env python3
"""compare.py [--save ФАЙЛ | --ref ФАЙЛ] ПАПКА — таблицы ci_bsl_meta против базы оригинала.

Папку индексирует `bsl-indexer index --force` (путь — в BSL_INDEXER), базу он пишет в
ПАПКА/.code-index. С --save таблицы оригинала сохраняются (json.gz), с --ref берутся
из такого файла без нового индекса. Программу порта даёт `cargo build` в этой папке,
другой путь к ней — в DUMP.

Порядок строк оригинал берёт у файловой системы. Чтобы сверить и его, соберите
`cc -shared -fPIC -o sortdir.so sortdir.c -ldl` и укажите полный путь в SORTDIR.

Код возврата: 0 — совпало, 1 — расхождения, 2 — оригинал не признал папку
конфигурацией 1С, 3 — сбой одной из программ.
"""
import argparse, collections, gzip, json, os, sqlite3, subprocess, sys, tempfile, unicodedata
from xml.parsers import expat
HERE = os.path.dirname(os.path.abspath(__file__))
INDEXER = os.environ.get("BSL_INDEXER", "bsl-indexer")
DUMP = os.environ.get("DUMP", HERE + "/target/debug/ci_bsl_meta_reference")
T = {
 "metadata_objects": "full_name, meta_type, name, synonym, attributes_json, synonyms_json, sub_config",
 "data_links": "from_object, from_path, to_object, link_kind, is_composite, is_universal, to_object_key",
 "metadata_modules": "full_name, object_name, module_type, object_id, property_id, config_version, code_path, extension_name",
 "config_manifest": "area, full_name, config_version",
 "metadata_parse_issues": "path, layer, owner, message",
}
# Эти связи и записи других слоёв собирает ci_bsl_parts.
FOREIGN = {"subsystem_content", "exchange_plan_content", "defined_type_content",
           "functional_option_location", "functional_option_content", "dcs_query"}

def stop(code, text):
    print(text)
    sys.exit(code)

def reference(root):
    ci = os.path.join(root, ".code-index")
    for n in ("index.db", "index.db-wal", "index.db-shm"):
        p = os.path.join(ci, n)
        if os.path.exists(p): os.remove(p)
    with tempfile.TemporaryDirectory() as home:
        env = dict(os.environ, HOME=home, CODE_INDEX_HOME=home)
        if os.environ.get("SORTDIR"): env["LD_PRELOAD"] = os.environ["SORTDIR"]
        r = subprocess.run([INDEXER, "index", root, "--force"], env=env, capture_output=True, text=True)
    if r.returncode: stop(3, "сбой оригинала: " + r.stdout[-2000:] + r.stderr[-2000:])
    db = sqlite3.connect(os.path.join(ci, "index.db"))
    if not db.execute("SELECT 1 FROM sqlite_master WHERE name = 'metadata_objects'").fetchone():
        stop(2, "оригинал не признал папку конфигурацией 1С: сверять нечего")
    rows = {}
    for t, cols in T.items():
        q = f"SELECT {cols} FROM {t}"
        if t in ("metadata_objects", "data_links", "metadata_modules"): q += " ORDER BY id"
        elif t == "metadata_parse_issues": q += " WHERE layer = 'object' ORDER BY rowid"
        rows[t] = [list(x) for x in db.execute(q)]
    rows["data_links"] = [x for x in rows["data_links"] if x[3] not in FOREIGN]
    return rows, [x[0] for x in db.execute("SELECT path FROM files")]

def in_nfc(rows, got):
    """Имена объектов из папок в разложенной форме порт приводит к NFC (DIFFERENCES.md), пути и тексты оставляет как есть.
    Имя макета EDT записано в самом описании: такая строка у порта та же, что у оригинала, и не меняется."""
    def named(row, at): return [unicodedata.normalize("NFC", v) if isinstance(v, str) and i in at else v for i, v in enumerate(row)]
    for table, at in (("metadata_objects", (0, 2)), ("data_links", (0,)), ("metadata_modules", (0, 1))):
        same = {json.dumps(r) for r in got[table]}
        # В описании макета (attributes_json) назван владелец.
        rows[table] = [r if json.dumps(r) in same else named(r, at + (4,) if r[1] == "Template" else at) for r in rows[table]]

def port(root, files):
    with tempfile.NamedTemporaryFile("w", suffix=".txt") as f:
        f.write("\n".join(files)); f.flush()
        r = subprocess.run([DUMP, root, f.name], capture_output=True, text=True)
    if r.returncode: stop(3, "сбой порта: " + r.stderr[-2000:])
    rows = {t: [] for t in T}
    for line in r.stdout.split("\n"):
        if line:
            t, row = json.loads(line); rows[t].append(row)
    return rows, r.stderr.strip()

def is_damaged(root, path):
    """Повреждён ли файл на самом деле: решает expat, а не порт."""
    try:
        with open(os.path.join(root, path), "rb") as f: expat.ParserCreate().Parse(f.read(), True)
    except (OSError, expat.ExpatError): return True
    return False

def drop_marks(root, ref, got):
    """Порт отмечает и те повреждённые файлы, о которых оригинал молчит (DIFFERENCES.md): верные отметки
    не сверяются, лишняя остаётся расхождением. Строк оборванной описи у порта нет."""
    known, count = {json.dumps(r) for r in ref["metadata_parse_issues"]}, 0
    for row in list(got["metadata_parse_issues"]):
        if json.dumps(row) not in known and is_damaged(root, row[0]):
            got["metadata_parse_issues"].remove(row); count += 1
            if row[1] == "manifest": ref["config_manifest"] = [r for r in ref["config_manifest"] if r[0] != row[2]]
    return count

def main():
    a = argparse.ArgumentParser()
    a.add_argument("root"); a.add_argument("--save"); a.add_argument("--ref")
    a = a.parse_args()
    root = os.path.abspath(a.root)
    if a.ref:
        with gzip.open(a.ref, "rt") as f: ref, files = json.load(f)
    else: ref, files = reference(root)
    if a.save:
        with gzip.open(a.save, "wt") as f: json.dump([ref, files], f, ensure_ascii=False)
    got, log = port(root, files)
    marks = drop_marks(root, ref, got)
    in_nfc(ref, got)
    total = moved = 0
    for t in T:
        x, y = (collections.Counter(json.dumps(r, ensure_ascii=False) for r in rows[t]) for rows in (ref, got))
        miss, extra = list((x - y).elements()), list((y - x).elements())
        total += len(miss) + len(extra)
        order = "порядок совпал" if ref[t] == got[t] else "ПОРЯДОК ИНОЙ" if x == y else "-"
        moved += order == "ПОРЯДОК ИНОЙ"
        print(f"  {t:24} эталон {len(ref[t]):7} порт {len(got[t]):7} нет в порте {len(miss):5} лишних {len(extra):5} {order}")
        for name, rows in (("-", miss), ("+", extra)):
            for r in rows[:4]: print("    ", name, r[:600])
    print("итого расхождений:", total, "| таблиц в ином порядке:", moved, "| отметок о повреждениях сверх оригинала:", marks, "|", log)
    # Без SORTDIR порядок оригинала случаен, и его отличие — не расхождение.
    sys.exit(1 if total or (moved and (a.ref or os.environ.get("SORTDIR"))) else 0)
main()
