#!/usr/bin/env python3
"""Инструменты 1С: сервер порта против `bsl-indexer serve`, от исходных файлов до ответа.

    cc -shared -fPIC -o sortdir.so ../ci_bsl_meta/sortdir.c -ldl
    LD_PRELOAD=./sortdir.so bsl-indexer index КОРЕНЬ    # один раз на каждый корень
    cargo build --release -p ci_mcp
    python3 -I compare.py --original ПУТЬ/bsl-indexer --port ПУТЬ/release/ci_mcp \\
        --work ПАПКА КОРЕНЬ... [--tool ИМЯ] [--show N] [--per-tool N] [--part 1/4] \\
        [--settings $'[cap]\\ncap_enabled = false\\n']

Порт строит индекс и данные 1С сам, базу оригинала читает только составитель вызовов. С обеих
сторон работают демон и `serve` с одинаковыми настройками из ПАПКА/original и ПАПКА/port. Разные
ответы целиком дописываются в ПАПКА/differences.jsonl.
Сравнивается текст ответа MCP вместе с порядком ключей, без времени индексации и размера сжатых
текстов: порт их не сжимает. sortdir.so закрепляет порядок файлов: у оригинала он зависит от диска.
Вызовы 16 инструментов составляет ../ci_bsl_tools/compare.py, здесь добавлены bsl_sql и
общие инструменты, в ответы которых входят привязки 1С.
"""
import argparse
import atexit
import collections
import concurrent.futures
import json
import os
import sqlite3
import subprocess
import time
import types

HERE = os.path.dirname(os.path.abspath(__file__))
CALLS = os.path.join(HERE, "../ci_bsl_tools/compare.py")
# Добавка к настройкам серверов, задаёт --settings.
EXTRA = ""
VOLATILE = ("indexed_at", "mtime", "compressed_bytes")


def call_maker():
    """Модуль с классом Calls; сам он при загрузке запустил бы сверку."""
    with open(CALLS) as file:
        source = file.read()
    module = types.ModuleType("calls")
    exec(compile(source[:source.rindex("\nmain()")], CALLS, "exec"), module.__dict__)
    return module


def sql_calls(calls):
    tool = "bsl_sql"
    for (name, sql) in calls.rows("SELECT name, sql FROM sqlite_master WHERE type='table' AND name NOT LIKE '%fts%' "
                                  "AND name NOT LIKE 'sqlite%' ORDER BY 1"):
        calls.add(tool, {"sql": f"SELECT count(*) AS n FROM {name}"})
        calls.add(tool, {"sql": f"SELECT * FROM {name} ORDER BY 1, 2 LIMIT 3"})
    for sql in [
        "SELECT meta_type, count(*) AS n FROM metadata_objects GROUP BY meta_type ORDER BY n DESC, meta_type",
        "SELECT full_name FROM metadata_objects WHERE name LIKE 'А%' ORDER BY full_name LIMIT 20",
        "SELECT call_type, count(*) FROM proc_call_graph GROUP BY 1 ORDER BY 1",
        "SELECT to_object, count(*) c FROM data_links GROUP BY to_object ORDER BY c DESC, 1 LIMIT 15",
        "SELECT o.full_name, count(m.full_name) FROM metadata_objects o LEFT JOIN metadata_modules m "
        "ON m.object_name = o.full_name GROUP BY o.full_name ORDER BY 2 DESC, 1 LIMIT 15",
        "SELECT name FROM functions f JOIN files ON files.id = f.file_id WHERE path LIKE '%ManagerModule%' "
        "ORDER BY path, name LIMIT 10",
        "SELECT нет FROM metadata_objects", "DELETE FROM metadata_objects", "", "SELECT 1; SELECT 2",
        "WITH t AS (SELECT 1 AS a) SELECT a + 1 AS b FROM t",
    ]:
        calls.add(tool, {"sql": sql})
    calls.add(tool, {"sql": "SELECT full_name FROM metadata_objects WHERE meta_type = ?1 ORDER BY 1", "params": ["Role"], "limit": 5})


def bound_calls(calls):
    names = calls.pick("SELECT DISTINCT name FROM functions ORDER BY 1", 150)
    names += calls.pick("SELECT DISTINCT callee_proc_name FROM proc_call_graph WHERE call_type <> 'direct' ORDER BY 1", 150)
    places = calls.pick("SELECT f.path, n.name FROM functions n JOIN files f ON f.id=n.file_id ORDER BY n.id", 150)
    callees = calls.pick("SELECT DISTINCT callee FROM calls ORDER BY 1", 60)
    for name in names + callees + ["НетТакой", ""]:
        for tool in ("get_callers", "get_callees"):
            calls.add(tool, {"function_name": name})
        calls.add("get_callers", {"function_name": name.lower(), "limit": calls.random.choice([1, 3, 200])})
    for name in names:
        calls.add("get_callers", {"function_name": name, "include_event_xml": True})
        calls.add("get_function", {"name": name})
        calls.add("find_symbol", {"name": name})
        calls.add("search_function", {"query": name})
        calls.add("grep_body", {"pattern": name})
        calls.add("grep_code", {"regex": name, "limit": 5})
        calls.add("get_call_tree", {"root": name, "direction": calls.random.choice(["callers", "callees"]),
                                    "max_depth": calls.random.choice([1, 2, 4])})
    for path, name in places:
        folder = path.split("/")[0] + "/**"
        calls.add("get_function", {"name": name, "path": path})
        calls.add("get_callers", {"function_name": name, "callee_path_glob": path})
        calls.add("get_callers", {"function_name": name, "path_glob": folder})
        calls.add("get_callees", {"function_name": name, "path_glob": path})
    edges = calls.pick("SELECT caller_proc_key, callee_proc_name FROM proc_call_graph ORDER BY id", 100)
    for (first, _), (_, second) in zip(edges, edges[1:] + edges[:1]):
        calls.add("find_path", {"from": first.split("::")[-1], "to": second.split(".")[-1]})
    for caller, callee in edges:
        calls.add("find_path", {"from": caller.split("::")[-1], "to": callee})


def former_calls(calls):
    """Прежние имена внешних отчётов и обработок, в том числе у тёзок."""
    for (name,) in calls.rows("SELECT full_name FROM metadata_objects WHERE meta_type LIKE 'External%' ORDER BY 1"):
        former = name.replace("External", "", 1)
        plain = former.split(" (")[0]
        for spelled in {name, former, plain, plain.lower()}:
            for tool, key in [("get_object_structure", "full_name"), ("get_object_profile", "full_name"),
                              ("get_dcs_schema", "full_name"), ("get_data_links", "object"), ("find_references", "object"),
                              ("get_form_handlers", "owner_full_name"), ("get_register_writers", "object")]:
                calls.add(tool, {key: spelled})
            calls.add("get_form_handlers", {"owner_full_name": spelled, "form_name": "Форма"})
            calls.add("get_dcs_schema", {"full_name": spelled + ".Template.Схема"})
            calls.add("find_data_path", {"from": spelled, "to": "Catalog.Цены"})
        folder = plain.replace(".", "s.", 1)
        for sql in [f"SELECT full_name FROM metadata_objects WHERE full_name = '{plain}'",
                    f"SELECT full_name FROM metadata_objects WHERE full_name <> '{plain}' ORDER BY 1",
                    f"SELECT full_name FROM metadata_objects WHERE full_name IN ('Catalog.Х', '{plain}')",
                    f"SELECT owner_full_name, form_name FROM metadata_forms WHERE owner_full_name LIKE '{folder}%' ORDER BY 1, 2",
                    f"SELECT to_object FROM data_links WHERE from_object GLOB '{plain}*' ORDER BY 1",
                    f"SELECT from_object FROM data_links WHERE '{plain}' < from_object ORDER BY 1",
                    f"SELECT callee_proc_name FROM proc_call_graph WHERE caller_proc_key LIKE 'form::{folder}::%' ORDER BY 1",
                    f"SELECT count(*) FROM functions WHERE name = '{plain}'"]:
            calls.add("bsl_sql", {"sql": sql})
        for sql in ["SELECT template_full_name FROM dcs_schemas WHERE owner_full_name = ?1",
                    "SELECT full_name FROM metadata_objects WHERE full_name IN (?, ?) AND name <> ?"]:
            calls.add("bsl_sql", {"sql": sql, "params": [plain, "Catalog.Цены", "Х"][:1 + 2 * sql.count("(?,")]})


def page_calls(calls):
    """Те же вызовы страницами: смещение, предел, список, малый размер ответа."""
    known = [call for call in calls.out if call["kind"] not in ("bsl_sql", "get_line_context")]
    for call in calls.random.sample(known, min(6000, len(known))):
        extra = calls.random.choice([
            {"offset": 1}, {"offset": 3, "limit": 2}, {"limit": 1}, {"offset": 100}, {"list": True},
            {"list": True, "offset": 2}, {"list": True, "max_response_bytes": 1500}, {"offset": -1}, {"offset": "2"},
            {"offset": 2, "max_response_bytes": 900}])
        calls.add(call["kind"], {**call["args"], **extra})
    for sql in ["SELECT full_name FROM metadata_objects ORDER BY full_name", "SELECT path FROM files",
                "SELECT caller_proc_key, callee_proc_name FROM proc_call_graph ORDER BY 1, 2"]:
        for offset in (0, 1, 7, 10**6):
            for limit in (1, 5, 500, 5000):
                calls.add("bsl_sql", {"sql": sql, "offset": offset, "limit": limit})


class Server:
    """Демон и клиент MCP по stdio к серверу; у порта и оригинала команды одинаковые."""

    def __init__(self, binary, root, home):
        os.makedirs(home, exist_ok=True)
        settings = os.path.join(home, "daemon.toml")
        with open(settings, "w") as config:
            config.write(f'[daemon]\nhttp_host = "127.0.0.1"\nhttp_port = 0\n\n[[paths]]\npath = {json.dumps(root)}\n'
                         'alias = "repo"\nlanguage = "bsl"\n\n'
                         '[mcp]\nmass_mode_tools = ["get_object_structure", "get_function", "read_file"]\n')
            config.write(EXTRA)
        self.env = dict(os.environ, CODE_INDEX_HOME=home)
        self.binary = binary
        self.started = time.time()
        self.log = open(os.path.join(home, "serve.log"), "wb")
        self.daemon = subprocess.Popen([binary, "daemon", "run"], stdin=subprocess.DEVNULL, stdout=self.log,
                                       stderr=self.log, env=self.env)
        # Сверка может упасть посередине, а демон сам не закончит.
        atexit.register(self.daemon.terminate)
        self.process = subprocess.Popen([binary, "serve", "--config", settings], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=self.log, env=self.env)
        self.number = 0
        self.ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                "clientInfo": {"name": "compare", "version": "0"}})
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        probe = {"name": "get_callers", "arguments": {"repo": "repo", "function_name": "НетТакой"}}
        while '"message"' in answer_of(self.ask("tools/call", probe)):
            if self.daemon.poll() is not None:
                raise RuntimeError(f"демон {binary} завершился, журнал — {self.log.name}")
            time.sleep(1)
        self.ready = time.time() - self.started

    def send(self, message):
        self.process.stdin.write((json.dumps(message, ensure_ascii=False) + "\n").encode())
        self.process.stdin.flush()

    def ask(self, method, params):
        self.number += 1
        self.send({"jsonrpc": "2.0", "id": self.number, "method": method, "params": params})
        while True:
            line = self.process.stdout.readline()
            if not line:
                raise RuntimeError(f"{self.binary} завершился, журнал — {self.log.name}")
            reply = json.loads(line)
            if reply.get("id") == self.number:
                return reply

    def timed(self, call):
        """Ответ инструмента и время в мс."""
        started = time.time()
        text = answer_of(self.ask("tools/call", {"name": call["name"], "arguments": call["args"]}))
        return text, int((time.time() - started) * 1000)

    def memory(self):
        """Наибольшая память демона и сервера, МиБ."""
        out = []
        for process in (self.daemon, self.process):
            with open(f"/proc/{process.pid}/status") as status:
                out += [int(line.split()[1]) // 1024 for line in status if line.startswith("VmHWM")]
        return out

    def close(self):
        self.process.stdin.close()
        self.process.wait(30)
        self.daemon.terminate()
        self.daemon.wait(60)


def answer_of(reply):
    if "error" in reply:
        return "ошибка протокола: " + reply["error"]["message"]
    return reply["result"]["content"][0]["text"]


def comparable(text):
    """Пары «ключ, значение» по порядку; не JSON остаётся текстом."""
    try:
        return json.loads(text, object_pairs_hook=lambda pairs: [[k, v] for k, v in pairs if k not in VOLATILE])
    except ValueError:
        return text


def reread(number):
    """Число после разбора в serde_json без `float_roundtrip`: через него сервер оригинала пропускает ответ."""
    mantissa, _, power = repr(number).partition("e")
    whole, _, fraction = mantissa.partition(".")
    power = int(power or 0) - len(fraction)
    digits = float(int(whole + fraction))
    return digits / 10.0**-power if power < 0 else digits * 10.0**power


def score_groups(text, change):
    """Находки search_terms группами равного веса; порядок внутри группы у оригинала случаен."""
    try:
        rows = json.loads(text)["result"]["results"]
        groups = collections.defaultdict(list)
        for row in rows:
            groups[change(row["score"])].append((row["proc_key"], row["terms"]))
        found = [[score, sorted(items)] for score, items in groups.items()]
        # Последнюю группу мог разрезать limit: в ней сверяется только число находок.
        return found[:-1], found[-1][0], len(found[-1][1])
    except (ValueError, KeyError, TypeError, IndexError):
        return None


def place(ours, theirs):
    at = next((i for i, (x, y) in enumerate(zip(ours, theirs)) if x != y), min(len(ours), len(theirs)))
    return f"    порт:     …{ours[max(0, at - 100):at + 250]}\n    оригинал: …{theirs[max(0, at - 100):at + 250]}"


def compare(options, maker, root, totals):
    name = os.path.basename(root.rstrip("/"))
    conn = sqlite3.connect(f"file:{root}/.code-index/index.db?mode=ro", uri=True)
    calls = maker.Calls(conn, name)
    for group in [group for group in maker.GROUPS if group.__name__ != "binding_calls"] + [sql_calls, bound_calls, former_calls, page_calls]:
        try:
            group(calls)
        except (IndexError, ValueError):
            print(f"{name}: для {group.__name__} нет данных")
    conn.close()
    seen, unique, count = set(), [], collections.Counter()
    calls.random.shuffle(calls.out)
    for call in calls.out:
        line = json.dumps(call, ensure_ascii=False, sort_keys=True)
        if options.tool in ("", call["kind"]) and line not in seen and count[call["kind"]] < options.per_tool:
            seen.add(line)
            count[call["kind"]] += 1
            unique.append({"name": call["kind"], "args": {"repo": "repo", **call["args"]}})
    part, parts = map(int, options.part.split("/"))
    unique = unique[part - 1::parts]
    print(f"{name}: вызовов {len(unique)}", flush=True)
    original = Server(options.original, root, os.path.join(options.work, "original"))
    port = Server(options.port, root, os.path.join(options.work, "port"))
    print(f"{name}: готовность порта {port.ready:.0f} с, оригинала {original.ready:.0f} с", flush=True)
    listed = [[tool["name"] for tool in server.ask("tools/list", {})["result"]["tools"]] for server in (port, original)]
    print(f"{name}: инструментов {len(listed[0])}, порядок как у оригинала: {listed[0] == listed[1]}", flush=True)
    shown = collections.Counter()
    done = 0
    differences = open(os.path.join(options.work, "differences.jsonl"), "a")
    pool = concurrent.futures.ThreadPoolExecutor(2)
    for call in unique:
        # Серверы отвечают одновременно: сверка вдвое короче, время каждого — при занятом соседе.
        waiting = pool.submit(original.timed, call)
        ours, spent = port.timed(call)
        theirs, spent_there = waiting.result()
        total = totals[call["name"]]
        total[0] += 1
        total[2] = max(total[2], spent)
        total[3] = max(total[3], spent_there)
        total[5] += spent
        total[6] += spent_there
        done += 1
        if done % 1000 == 0:
            print(f"{name}: {done}, расхождений {sum(t[1] for t in totals.values())}", flush=True)
        if comparable(ours) != comparable(theirs):
            groups = score_groups(theirs, float) if call["name"] == "search_terms" else None
            if groups is not None and groups == score_groups(ours, reread):
                total[4] += 1
                continue
            total[1] += 1
            differences.write(json.dumps({"call": call, "port": ours, "original": theirs}, ensure_ascii=False) + "\n")
            shown[call["name"]] += 1
            if shown[call["name"]] <= options.show:
                print(f"{name} {json.dumps(call, ensure_ascii=False)[:400]}\n{place(ours, theirs)}", flush=True)
    print(f"{name}: память демона и сервера, МиБ: порт {port.memory()}, оригинал {original.memory()}", flush=True)
    port.close()
    original.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--original", required=True)
    parser.add_argument("--port", required=True)
    parser.add_argument("--work", required=True)
    parser.add_argument("--tool", default="")
    parser.add_argument("--show", type=int, default=2)
    parser.add_argument("--per-tool", type=int, default=100_000)
    parser.add_argument("--part", default="1/1")
    parser.add_argument("--settings", default="", help="строки, которые дописать в daemon.toml обеих сторон")
    parser.add_argument("roots", nargs="+")
    options = parser.parse_args()
    global EXTRA
    EXTRA = options.settings
    maker = call_maker()
    totals = collections.defaultdict(lambda: [0, 0, 0, 0, 0, 0, 0])
    for root in options.roots:
        compare(options, maker, os.path.abspath(root), totals)
    for tool, (count, wrong, ours, theirs, ties, spent, spent_there) in sorted(totals.items()):
        note = f", ещё {ties} — порядок равных находок и последняя цифра score" if ties else ""
        print(f"{tool}: сравнений {count}, расхождений {wrong}{note}, самый долгий вызов {ours} мс (оригинал {theirs} мс), "
              f"в среднем {spent // count} мс (оригинал {spent_there // count} мс)")
    print(f"всего {sum(t[0] for t in totals.values())}, расхождений {sum(t[1] for t in totals.values())}")


if __name__ == "__main__":
    main()
