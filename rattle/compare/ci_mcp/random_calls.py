#!/usr/bin/env python3
"""Случайные вызовы всех 43 инструментов на любом настоящем репозитории: порт против оригинала.

    python3 rattle/compare/ci_mcp/random_calls.py ОРИГИНАЛ/bsl-indexer ПОРТ/ci_mcp ЯЗЫК РЕПОЗИТОРИЙ [--seconds 50] [--seed 1] [--tools А,Б] [--show 3]

Каждая программа строит индекс своей копии с нуля и поднимает демон и сервер. Имена, пути и строки для вызовов берутся из базы
оригинала, параметры - из схемы инструмента, поэтому новый параметр попадает в вызовы сам. Ответы сверяются поле за полем; не
сравниваются номера строк базы, время индексации и время вычисления ревизии git, размеры сжатого текста. Код 0 - расхождений нет, 1 - есть, 2 - сверка не состоялась.
"""
import argparse
import atexit
import collections
import json
import os
import random
import re
import shutil
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ci_tools"))
from compare import DROP, differences, of_original  # noqa: E402
from mcp_client import Mcp  # noqa: E402

DROP.add("resolved_at")  # когда вычислена ревизия git: у двух программ это разные секунды
HEAD = "[daemon]\nhttp_host = \"127.0.0.1\"\nhttp_port = 0\n[mcp]\ndedup_enabled = false\n"


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def sorted_folders(work: Path) -> dict[str, str]:
    """Порядок файлов в базе оригинала зависит от диска. Порт читает папки по именам; так же заставляем и оригинал."""
    library = work / "sortdir.so"
    subprocess.run(["cc", "-shared", "-fPIC", "-o", str(library), str(Path(__file__).resolve().parents[1] / "ci_bsl_meta/sortdir.c"), "-ldl"], check=True)
    return {"LD_PRELOAD": str(library)}


class Side:
    def __init__(self, program: str, repo: Path, language: str, home: Path, more: dict[str, str]):
        self.root, self.name = str(home / "repo"), Path(program).name
        shutil.copytree(repo, self.root, ignore=shutil.ignore_patterns(".code-index"), symlinks=True)
        config = home / "daemon.toml"
        config.write_text(f'{HEAD}[[paths]]\npath = {json.dumps(self.root, ensure_ascii=False)}\nalias = "r"\nlanguage = "{language}"\ngit = true\n', encoding="utf-8")
        env = {**os.environ, "CODE_INDEX_HOME": str(home), "HOME": str(home), **more}
        log = (home / "log").open("wb")
        began = time.monotonic()
        self.daemon = subprocess.Popen([program, "daemon", "run"], env=env, stdout=log, stderr=log)
        atexit.register(self.daemon.kill)
        while True:
            r = subprocess.run([program, "daemon", "status", "--json"], env=env, capture_output=True, text=True, check=False)
            try:
                paths = json.loads(r.stdout).get("paths") or []
                if paths and all(p.get("status") == "ready" for p in paths):
                    break
            except (ValueError, AttributeError):
                pass
            if self.daemon.poll() is not None or time.monotonic() - began > 1500:
                print(f"{program}: демон не готов: {r.stdout[-500:]}{r.stderr[-500:]}{(home / 'log').read_text(errors='replace')[-1500:]}")
                sys.exit(2)
            time.sleep(0.3)
        self.ready = time.monotonic() - began
        port = free_port()
        self.server = subprocess.Popen([program, "serve", "--transport", "http", "--port", str(port), "--config", str(config)], env=env, stdout=log, stderr=log)
        atexit.register(self.server.kill)
        for _ in range(600):
            try:
                self.client = Mcp(port)
                break
            except OSError:
                time.sleep(0.1)
        else:
            sys.exit(2)
        self.tools = self.client.rpc("tools/list", {})["result"]["tools"]
        self.spent = collections.Counter()

    def call(self, tool: str, args: dict):
        began = time.monotonic()
        try:
            got = of_original(self.client, tool, args)
        except Exception as exc:  # noqa: BLE001 - обрыв соединения тоже ответ
            got = {"обрыв": f"{type(exc).__name__}: {exc}"}
        self.spent[tool] += time.monotonic() - began
        text = json.dumps(got, ensure_ascii=False).replace(self.root, "<корень>")
        # Два текста одного отказа, у оригинала выбор зависит от языка: ci_tools/DIFFERENCES.md, «callee_path_glob».
        return json.loads(text.replace("get_callers: поддерживается только для BSL", "callee_path_glob поддерживается только для BSL"))

    def alive(self) -> bool:
        return self.daemon.poll() is None and self.server.poll() is None


class Words:
    """Имена, пути и строки из базы оригинала."""

    def __init__(self, root: str, rng: random.Random):
        self.rng = rng
        db = sqlite3.connect(f"file:{root}/.code-index/index.db?mode=ro", uri=True)
        db.text_factory = lambda b: b.decode("utf-8", "replace")

        def some(sql: str, count: int = 400) -> list:
            try:
                return [r[0] for r in db.execute(f"SELECT v FROM ({sql}) WHERE v IS NOT NULL AND v <> '' ORDER BY random() LIMIT {count}")]
            except sqlite3.Error:
                return []
        db.create_function("random", 0, lambda: rng.getrandbits(40))
        self.functions = some("SELECT DISTINCT name AS v FROM functions") or ["main"]
        self.classes = some("SELECT DISTINCT name AS v FROM classes") or ["Main"]
        self.variables = some("SELECT DISTINCT name AS v FROM variables")
        self.callees = some("SELECT DISTINCT callee AS v FROM calls") or self.functions
        self.modules = some("SELECT DISTINCT module AS v FROM imports") or ["os"]
        self.paths = some("SELECT path AS v FROM files", 600)
        self.languages = some("SELECT DISTINCT language AS v FROM files")
        self.bodies = some("SELECT body AS v FROM functions") or ["x"]
        self.objects = some("SELECT full_name AS v FROM metadata_objects")
        self.synonyms = some("SELECT synonym AS v FROM metadata_objects")
        self.kinds = some("SELECT DISTINCT meta_type AS v FROM metadata_objects")
        self.forms = some("SELECT DISTINCT owner_full_name AS v FROM metadata_forms")
        self.form_names = some("SELECT DISTINCT form_name AS v FROM metadata_forms")
        self.roles = some("SELECT DISTINCT role_name AS v FROM role_rights")
        self.events = some("SELECT DISTINCT event AS v FROM event_subscriptions")
        self.handlers = some("SELECT DISTINCT handler_module AS v FROM event_subscriptions")
        self.keys = some("SELECT DISTINCT caller_proc_key AS v FROM proc_call_graph")
        self.tables = some("SELECT name AS v FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE 'fts_%'")
        self.columns = {t: [c[1] for c in db.execute(f'PRAGMA table_info("{t}")') if c[1] not in ("content_blob", "id", "indexed_at", "updated_at", "file_id", "mtime")] for t in self.tables}
        self.links = [tuple(r) for r in db.execute("SELECT caller, callee FROM calls WHERE caller <> '<module>' LIMIT 4000")]
        try:
            self.data_links = [tuple(r) for r in db.execute("SELECT from_object, to_object FROM data_links LIMIT 4000")]
        except sqlite3.Error:
            self.data_links = []
        self.with_forms = self.forms or self.objects
        db.close()

    def pick(self, *lists):
        lists = [x for x in lists if x]
        return self.rng.choice(self.rng.choice(lists)) if lists else "нет"

    def bent(self, name: str) -> str:
        """Имя, каким его мог бы дать человек: чаще точное, иначе часть, чужое или с лишним."""
        r = self.rng.random()
        if r < 0.82:
            return name
        if r < 0.9:
            return name[: max(1, len(name) * 2 // 3)]
        return self.rng.choice([name + "Нет", f" {name}", "", name.replace(".", "::"), "zz_нет_такого"])

    def word(self) -> str:
        body = self.pick(self.bodies)
        words = re.findall(r"\w{3,}", body[:4000])
        return self.rng.choice(words) if words else "return"

    def regex(self) -> str:
        w = self.word()
        return self.rng.choice([w, rf"\b{w}\b", f"{w[:3]}\\w+", f"(?i){w}", f"{w}\\s*\\(", f"^\\s*{w}", f"{w}|{self.word()}", f"[{w[0]}-{w[0]}]{w[1:]}", f"{w[:-1]}{w[-1]}?", f"{w}.*{self.word()}", f"({w}"])

    def glob(self) -> str:
        p = self.pick(self.paths)
        parts, name = p.split("/"), p.rsplit("/", 1)[-1]
        ext = name.rsplit(".", 1)[-1]
        return self.rng.choice([f"**/*.{ext}", f"*.{ext}", f"{parts[0]}/**", p, f"**/{name}", f"{parts[0]}/*", f"**/{{{name},x}}", f"**/{name[:2]}*", "**", "/".join(parts[:-1]) + "/*", f"[!{name[0]}]*.{ext}", "{плохо"])

    def pattern(self) -> str:
        body = self.pick(self.bodies)
        lines = [x.strip() for x in body.splitlines() if x.strip()]
        line = self.rng.choice(lines) if lines else "x"
        at = self.rng.randrange(max(1, len(line)))
        return self.rng.choice([self.word(), line[:40], line[at:at + self.rng.randint(1, 20)] or "a", self.word().upper()])


# Инструменты, где предел по умолчанию велик: без малого `limit` ответ с тысячами строк съел бы время прогона.
def sql(w: Words) -> tuple[str, list]:
    rng, t = w.rng, w.pick(w.tables)
    cols = w.columns[t] or ["1"]
    a, b = rng.choice(cols), rng.choice(cols)
    name = w.pick(w.objects, w.functions, w.paths).replace("'", "''")
    order = ", ".join(str(i + 1) for i in range(2))
    forms = [
        f"SELECT COUNT(*) FROM {t}", f"SELECT {a}, COUNT(*) AS n FROM {t} GROUP BY {a} ORDER BY n DESC, 1 LIMIT 20", f"SELECT DISTINCT {a}, {b} FROM {t} ORDER BY {order} LIMIT 30",
        f"SELECT {a}, {b} FROM {t} WHERE {a} LIKE '%{name[:4]}%' ORDER BY {order} LIMIT 20", f"SELECT {a} FROM {t} WHERE {a} = '{name}' OR {b} = '{name}' ORDER BY 1",
        f"SELECT MAX({a}), MIN({b}), SUM(LENGTH({a})) FROM {t}", f"SELECT f.path, COUNT(*) FROM functions x JOIN files f ON f.id = x.file_id GROUP BY f.path ORDER BY 2 DESC, 1 LIMIT 15",
        f"WITH c AS (SELECT {a} AS k, COUNT(*) AS n FROM {t} GROUP BY 1) SELECT k, n FROM c WHERE n > 1 ORDER BY n DESC, k LIMIT 10", f"SELECT {a} FROM {t} WHERE {a} IN (SELECT {b} FROM {t}) ORDER BY 1 LIMIT 10",
        f"SELECT UPPER({a}), SUBSTR({b}, 1, 5), COALESCE({a}, 'нет') FROM {t} ORDER BY 1, 2, 3 LIMIT 5", f"SELECT {a} FROM {t} EXCEPT SELECT {b} FROM {t} ORDER BY 1 LIMIT 10", f"SELECT nope FROM {t}", f"DELETE FROM {t}",
        f"SELECT {a}, ROW_NUMBER() OVER (ORDER BY {a}, {b}) FROM {t} LIMIT 5", f"SELECT {a} FROM {t} WHERE {a} = ? ORDER BY 1 LIMIT 5", f"SELECT {a}, {b} FROM {t} LIMIT 7", f"SELECT CASE WHEN {a} IS NULL THEN 0 ELSE 1 END AS k, COUNT(*) FROM {t} GROUP BY k ORDER BY k",
    ]
    text = rng.choice(forms)
    return text, [name] if "?" in text else []


def value(w: Words, tool: str, key: str, spec: dict):
    rng = w.rng
    kind = spec.get("type")
    kind = kind[0] if isinstance(kind, list) else kind
    if "enum" in spec:
        return rng.choice(spec["enum"])
    if kind == "boolean":
        return rng.random() < 0.5
    if kind == "integer":
        if key in ("line", "line_start", "start_line"):
            return rng.choice([1, 2, rng.randint(1, 400), 0, 10**6])
        if key in ("line_end", "end_line"):
            return rng.choice([1, 40, rng.randint(1, 600), 10**6])
        if key == "max_response_bytes":
            return rng.choice([0, 500, 1500, 4000, 20000])
        if key == "max_chars":
            return rng.choice([0, 1, 200, 3000])
        if "depth" in key:
            return rng.choice([0, 1, 2, 3, 4])
        if "offset" in key:
            return rng.choice([0, 1, 3, 10, 200, 10**6])
        return rng.choice([0, 1, 2, 5, 17, 60, 300, 10**6 if tool.startswith("git") else 40])
    if key in ("path_glob", "callee_path_glob", "glob"):
        return w.glob()
    if key == "path":
        return w.bent(w.pick(w.paths))
    if key == "path_prefix":
        p = w.pick(w.paths)
        return p[: rng.randint(0, len(p))]
    if key == "language":
        return rng.choice([w.pick(w.languages), w.pick(w.languages), "bsl", "нет"])
    if key == "regex":
        return w.regex()
    if key == "pattern":
        return w.glob() if tool == "list_files" else w.pattern()
    if key == "query":
        return w.pattern() if tool.startswith("grep") else rng.choice([w.word(), f"{w.word()} {w.word()}", w.pick(w.functions), w.word()[:4] + "*", f'"{w.word()} {w.word()}"', f"{w.word()} OR {w.word()}", w.pick(w.synonyms, w.functions)])
    if key in ("rev", "from", "to") and tool.startswith("git"):
        return rng.choice(["HEAD", "HEAD~1", "HEAD~3", "HEAD^", "HEAD~20", "1 week ago", "main", "нет-такой", "2026-01-01"])
    if key == "tz":
        return rng.choice(["+03:00", "UTC", "-05:30", "нет"])
    if key in ("root", "function_name", "callee", "caller"):
        return w.bent(w.pick(w.functions, w.callees, w.keys if tool.startswith("find") else []))
    if key == "module":
        return w.bent(w.pick(w.modules))
    if key == "name":
        return w.bent(w.pick(w.roles, w.objects) if tool == "get_role_rights" else w.pick(w.classes) if "class" in tool else w.pick(w.functions) if tool != "find_symbol" else w.pick(w.functions, w.classes, w.variables, w.modules))
    if key in ("full_name", "object", "source"):
        return w.bent(w.pick(w.with_forms if "form" in tool else w.objects))
    if key == "owner_full_name":
        return w.bent(w.pick(w.with_forms))
    if key == "form_name":
        return w.bent(w.pick(w.form_names))
    if key == "role":
        return w.bent(w.pick(w.roles))
    if key in ("object_name", "name_like"):
        return w.pick(w.objects).split(".")[-1][: rng.randint(2, 12)]
    if key == "meta_type":
        return w.pick(w.kinds)
    if key == "event":
        return w.pick(w.events)
    if key == "handler_module":
        return w.pick(w.handlers)
    if key == "repos":
        return rng.choice([["r"], ["*"], ["r", "нет"]])
    if key == "sections":
        words = re.findall(r"[a-z_]{4,}", json.dumps(spec))
        return rng.sample(words, min(len(words), rng.randint(1, 2))) if words else ["attributes"]
    if key == "expand":
        return [w.pick(w.objects)]
    return w.word()


def arguments(w: Words, tool: dict) -> dict:
    rng, name = w.rng, tool["name"]
    schema = tool.get("inputSchema") or {}
    props, need = schema.get("properties") or {}, set(schema.get("required") or [])
    args = {k: value(w, name, k, s) for k, s in props.items() if k in need and k != "repo"}
    extra = [k for k in props if k not in need and k not in ("repo", "repos", "file_id")]
    for k in rng.sample(extra, min(len(extra), rng.choice([0, 1, 1, 2, 2, 3]))):
        args[k] = value(w, name, k, props[k])
    if "repo" in props:
        args["repo"] = "r"
        if "repos" in props and rng.random() < 0.15:
            del args["repo"]
            args["repos"] = value(w, name, "repos", {})
    if name == "bsl_sql":
        args["sql"], args["params"] = sql(w)
        if not args["params"]:
            del args["params"]
    if name in ("find_path", "find_path_bsl") and w.links and rng.random() < 0.7:
        args["from"], args["to"] = rng.choice(w.links)
    if name == "find_data_path" and w.data_links and rng.random() < 0.7:
        args["from"], args["to"] = rng.choice(w.data_links)
    if name.startswith("grep") and not {"pattern", "query", "regex"} & set(args):
        args["regex" if rng.random() < 0.5 else "pattern"] = w.regex() if rng.random() < 0.5 else w.pattern()
    if name in ("get_function", "get_class", "get_imports", "get_role_rights", "get_dcs_schema") and rng.random() < 0.8:
        key = {"get_imports": "module", "get_role_rights": "role", "get_dcs_schema": "full_name"}.get(name, "name")
        args[key] = value(w, name, key, props[key])
    if name == "query_call_sites" and not {"callee", "caller", "path"} & set(args):
        args["callee"] = w.pick(w.callees)
    return args


def shape(where: str) -> str:
    return re.sub(r"\[\d+\]", "[]", where)


def gives_reason(found) -> bool:
    """Порт дописывает к ошибке выражения причину, см. ci_tools/DIFFERENCES.md."""
    _, was, now = found
    if not (isinstance(was, str) and isinstance(now, str)):
        return False
    return now.startswith(was + ": regex parse error:") and was.endswith("невалидный regex")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in ("original", "port", "language", "repo"):
        ap.add_argument(name)
    ap.add_argument("--seconds", type=float, default=50)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--tools", default="")
    ap.add_argument("--show", type=int, default=3)
    args = ap.parse_args()
    rng = random.Random(args.seed)
    work = Path(tempfile.mkdtemp(prefix="calls-"))
    atexit.register(shutil.rmtree, work, ignore_errors=True)
    for name in ("a", "b"):
        (work / name).mkdir()
    with ThreadPoolExecutor(2) as pool:
        old, new = pool.map(lambda x: Side(x[0], Path(args.repo), args.language, work / x[1], x[2]), ((args.original, "a", sorted_folders(work)), (args.port, "b", {})))
        print(f"{Path(args.repo).name}: оригинал готов за {old.ready:.0f} с, порт за {new.ready:.0f} с", flush=True)
        only = set(filter(None, args.tools.split(",")))
        if {t["name"] for t in old.tools} != {t["name"] for t in new.tools}:
            print("разный набор инструментов:", {t["name"] for t in old.tools} ^ {t["name"] for t in new.tools})
        tools = [t for t in old.tools if not only or t["name"] in only]
        words = Words(old.root, rng)
        total, wrong, groups = collections.Counter(), collections.Counter(), collections.defaultdict(list)
        end = time.monotonic() + args.seconds
        while time.monotonic() < end:
            rng.shuffle(tools)
            for tool in tools:
                if time.monotonic() > end:
                    break
                call = arguments(words, tool)
                a, b = pool.map(lambda s: s.call(tool["name"], call), (old, new))
                total[tool["name"]] += 1
                found = [x for x in differences(a, b) if not gives_reason(x)]
                if found:
                    wrong[tool["name"]] += 1
                    groups[tool["name"], shape(found[0][0])].append((call, found))
                if not (old.alive() and new.alive()):
                    print("УПАЛА ПРОГРАММА", "оригинал" if not old.alive() else "порт", tool["name"], json.dumps(call, ensure_ascii=False)[:800])
                    return 1
    for (tool, where), items in sorted(groups.items(), key=lambda x: (x[0][0], -len(x[1]))):
        print(f"{tool} {where}: {len(items)}")
        for call, found in items[: args.show]:
            print("   вызов", json.dumps(call, ensure_ascii=False)[:500])
            for at, was, now in found[:2]:
                print(f"      {at}\n        оригинал {json.dumps(was, ensure_ascii=False)[:350]}\n        порт     {json.dumps(now, ensure_ascii=False)[:350]}")
    slow = [(t, new.spent[t] / n, old.spent[t] / n) for t, n in total.items() if new.spent[t] / n > max(0.05, 3 * old.spent[t] / n)]
    for tool, mine, theirs in sorted(slow, key=lambda x: -x[1]):
        print(f"медленнее оригинала втрое: {tool}: {mine * 1000:.0f} мс против {theirs * 1000:.0f} мс")
    print(f"вызовов {sum(total.values())}, расхождений {sum(wrong.values())}: {dict(wrong)}")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
