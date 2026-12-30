#!/usr/bin/env python3
"""Карта порта против карты оригинала: чего порт не умеет из того, что умеет оригинал.

    python3 tools/map/compare_port.py --original ПУТЬ/bsl-indexer --port ПУТЬ/ci_mcp --out ПАПКА
    python3 tools/map/compare_port.py --reports ОРИГИНАЛ/report.json ПОРТ/report.json

Порт обязан пройти каждую проверку областей tool, param, answer и index, которую прошёл оригинал. Индекс порта для этого выгружает
программа rattle/compare/map_dump. Область source у каждого своя: там проверяются исходники, поэтому сбои порта печатаются отдельно.
Код 0 - порт не хуже оригинала и сам ничего не нарушил, 1 - есть проверки, которые он не прошёл, 2 - карта не построена.
Намеренное отличие записывается в accepted_port.json: {"id проверки": "причина"}.
"""
import argparse
import collections
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
AREAS = ("tool", "param", "answer", "index")
# То же самое под другим именем: у порта нет файла SQLite, целость его файлов видна по суммам страниц.
SAME = {"sqlite": "file"}


def build(binary: Path, out: Path, source: Path | None, dump: Path | None) -> None:
    out.mkdir(parents=True, exist_ok=True)
    more = (["--source", str(source)] if source else []) + (["--dump", str(dump)] if dump else [])
    with (out / "scan.log").open("wb") as log:
        subprocess.run([sys.executable, str(HERE / "scan.py"), "--binary", str(binary), "--baseline", "no", "--out", str(out), *more],
                       stdout=log, stderr=subprocess.STDOUT, check=False)


def report(out: Path) -> Path:
    found = sorted(out.glob("*/report.json"), key=lambda p: p.stat().st_mtime)
    if not found:
        print(f"Карта не построена, журнал: {out / 'scan.log'}", file=sys.stderr)
        sys.exit(2)
    return found[-1]


def twin(cid: str) -> str:
    """Имя той же проверки у порта."""
    head, _, last = cid.rpartition(".")
    return f"{head}.{SAME[last]}" if cid.startswith("integrity.") and last in SAME else cid


def main() -> int:
    sys.stdout.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--original", type=Path)
    ap.add_argument("--port", type=Path)
    ap.add_argument("--original-source", type=Path, default=ROOT, help="исходники оригинала; по умолчанию корень этого репозитория")
    ap.add_argument("--port-source", type=Path, default=ROOT / "rattle", help="исходники порта; по умолчанию rattle")
    ap.add_argument("--dump", type=Path, help="программа выгрузки индекса порта")
    ap.add_argument("--out", type=Path, default=Path("map-out"))
    ap.add_argument("--reports", type=Path, nargs=2)
    args = ap.parse_args()
    if args.reports:
        paths = args.reports
    elif args.original and args.port:
        # Прогоны идут по одному: проверки правок ждут демона, и соседний прогон делал бы их неустойчивыми.
        build(args.original, args.out / "original", args.original_source, None)
        build(args.port, args.out / "port", args.port_source, args.dump)
        paths = [report(args.out / "original"), report(args.out / "port")]
    else:
        ap.error("нужны --original и --port или --reports")
    old, new = ({c["id"]: c for c in json.loads(p.read_text(encoding="utf-8"))["checks"]} for p in paths)
    accepted = json.loads((HERE / "accepted_port.json").read_text(encoding="utf-8"))
    for name, checks in (("оригинал", old), ("порт", new)):
        for area in (*AREAS, "source"):
            count = collections.Counter(c["status"] for c in checks.values() if c["area"] == area)
            print(f"{name:9} {area:7} прошло {count['pass']}, не прошло {count['fail']}, пропущено {count['skip']}")
    must = [i for i, c in old.items() if c["area"] in AREAS and c["status"] == "pass"]
    bad = {i: twin(i) for i in must if new.get(twin(i), {}).get("status") != "pass"}
    own = {i: i for i, c in new.items() if c["status"] == "fail" and i not in bad.values()}  # этого не умеет и оригинал, либо проверка есть только у порта
    open_, known = {i: t for i, t in bad.items() if i not in accepted}, [i for i in bad if i in accepted]
    left = {i: t for i, t in own.items() if i not in accepted}
    better = [i for i, c in new.items() if c["area"] in AREAS and c["status"] == "pass" and old.get(i, {}).get("status") == "fail"]
    print(f"прошло у оригинала, но не у порта: {len(open_)}, не прошло у порта ещё: {len(left)}, намеренных отличий: {len(known)}, лучше оригинала: {len(better)}")
    for i in sorted({**open_, **left}):
        print(f"  {i}: {(new.get(twin(i)) or old.get(i, {})).get('title')}")
    result = [{"id": i, "tool": c.get("tool"), "title": c.get("title"), "status": new.get(twin(i), {}).get("status", "нет проверки"), "original": old.get(i, {}).get("status", "нет проверки"),
               "expected": c.get("expected"), "actual": new.get(twin(i), {}).get("actual")} for i in sorted({**open_, **left}) for c in [new.get(twin(i)) or old[i]]]
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "port-diff.json").write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding="utf-8")
    (args.out / "port-better.json").write_text(json.dumps(sorted(better), ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"подробно: {args.out / 'port-diff.json'}, лучше оригинала: {args.out / 'port-better.json'}")
    return 1 if open_ or left else 0


if __name__ == "__main__":
    sys.exit(main())
