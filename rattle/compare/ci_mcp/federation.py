#!/usr/bin/env python3
"""Сверка серверов на разных машинах: порт и оригинал во всех четырёх парах.

    python3 rattle/compare/ci_mcp/federation.py РАБОЧАЯ_ПАПКА ОРИГИНАЛ ПОРТ [ШАГ]

РАБОЧАЯ_ПАПКА — как у `tools.py`. Машины изображают адреса 127.0.0.1 и 127.0.0.2: у первой свой
репозиторий `mini`, `mix` и `onec` лежат на второй. Образец — пара из двух оригиналов; с ним
сравниваются два порта и обе смешанные пары. Затем обеим программам отправляются одни и те же
запросы другой машины и одни и те же правки `serve.toml`. Из вызовов `tools.py` берётся каждый
ШАГ-й (без него — пятый).

Не сравниваются тексты сетевых ошибок и позиция ошибки в теле запроса: у программ разные библиотеки."""

import collections
import http.client
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ci_tools"))
from cases import C  # noqa: E402
from compare import differences, key_order, of_original, strip  # noqa: E402
from mcp_client import Mcp  # noqa: E402
from protocol import free_port  # noqa: E402
from tools import LANGUAGES, Side, copy_for_port, moved  # noqa: E402

HERE, THERE = "127.0.0.1", "127.0.0.2"
HEAD = '[mcp]\ndedup_enabled = false\nmass_mode_tools = ["get_function"]\n[indexer]\nmax_code_file_size_bytes = 120000\n'
SETS = [
    ("grep_code", dict(regex="load_config|СуммаСтроки")), ("grep_code", dict(pattern="a|b")),
    ("grep_code", dict(regex=".", limit=30)), ("grep_code", dict(regex="return", limit=500, max_response_bytes=6000)),
    ("grep_code", dict(regex="нет такого zzz")), ("grep_code", dict(regex="(")), ("grep_code", {}),
    ("grep_code", dict(regex="def", language="python", context_lines=2, limit=9)),
    ("grep_text", dict(regex="TODO")), ("grep_text", dict(pattern="alpha", limit=3)),
    ("grep_text", dict(regex="сумма", path_glob="docs/**")), ("grep_text", dict(query="значение", glob="**/*.md")),
    ("list_files", {}), ("list_files", dict(pattern="**/*.py", limit=7)), ("list_files", dict(path="docs/")),
    ("list_files", dict(language="bsl")), ("list_files", dict(glob="[")),
    ("find_symbol", dict(name="save")), ("find_symbol", dict(symbol="Сохранить")), ("find_symbol", dict(query="load_config", path="src/**")),
    ("find_symbol", {}), ("find_symbol", dict(name="save", limit=1)), ("find_symbol", dict(name="save", limit=501)),
    ("get_object_structure", dict(full_name="Catalog.Файлы")), ("get_object_structure", dict(name_like="Файл")),
    ("get_object_structure", dict(meta_type="Catalog", limit=2)), ("get_object_structure", dict(full_name="Catalog.Нет")),
    ("get_object_structure", dict(name_like="а", limit=51)),
]
ONEC = [
    ("get_object_structure", dict(full_name="Catalog.Файлы")), ("get_object_structure", dict(name_like="Файл")),
    ("get_object_structure", dict(full_name="Catalog.Нет")), ("get_object_structure", {}),
    ("search_terms", dict(query="сохранить файл")), ("get_form_handlers", dict(owner_full_name="Catalog.Файлы", form_name="ФормаЭлемента")),
    ("get_event_subscriptions", dict(handler_module="РаботаСФайлами")), ("get_event_subscriptions", {}),
    ("find_references", dict(object="Catalog.Файлы")), ("find_references", {}), ("get_overrides", {}),
    ("find_path_bsl", {"from": "Сохранить", "to": "Проверить"}), ("get_data_links", dict(object="Catalog.Файлы")),
    ("get_role_rights", dict(object="Catalog.Файлы")), ("get_role_rights", dict(object="Catalog.Файлы", foo=1)), ("get_register_writers", dict(register="AccumulationRegister.Нет")),
]
OTHER = [
    ("get_stats", {}), ("get_stats", dict(repo="mix")), ("get_stats", dict(repo="nope")), ("health", {}), ("health", dict(brief=True)),
    ("git_log", dict(repo="mix")), ("git_diff", dict(repo="mix", path="a")), ("git_log", dict(repo="mix", limit="x")), ("git_log", dict(repo="mini")),
    ("get_function", dict(repo="mix", names=["save", "main"])), ("get_function", dict(repo="mix")),
    ("read_file", dict(repo="mix", path="src/utils.py", start_line=2, end_line=4)),
    ("find_symbol", dict(repo="m*", name="save")), ("grep_code", dict(repo="*x", pattern="load_config(")),
    ("search_function", dict(repo="gone", query="x")), ("find_symbol", dict(repo="gone", name="x")),
    ("get_stats", dict(repo="gone")), ("git_log", dict(repo="gone")), ("get_object_structure", dict(repo="gone", full_name="a")),
    ("find_symbol", dict(repos=["gone", "mini"], name="save")), ("find_symbol", dict(repos=["mini", "gone", "mix"], name="save")),
]


def budget(files=4096, size=64 << 20, matches=2**64 - 1):
    return dict(max_files=files, max_compressed_bytes=size, max_uncompressed_bytes=size, max_matches=matches)


def bounded(tool="grep_code", args=None, **more):
    body = dict(tool=tool, args=dict(repo="mix", regex="load_config") if args is None else args, budget=budget(),
                header_budget=budget(100, 256 << 10), limit=100, max_response_bytes=20000, timeout_ms=20000)
    return "bounded_search", {**body, **more}


# Запросы другой машины: адрес и тело.
RAW = [
    bounded(), bounded(limit=2), bounded(limit=0), bounded(limit=500), bounded(limit=501), bounded("list_files", dict(repo="mix"), limit=5),
    bounded("find_symbol", dict(repo="mix", name="save")), bounded("grep_text", dict(repo="mix", regex="alpha")),
    bounded("get_object_structure", dict(repo="onec", full_name="Catalog.Файлы"), limit=50),
    bounded("get_object_structure", dict(repo="onec", full_name="Catalog.Файлы"), limit=51),
    bounded("get_object_structure", dict(repo="onec", full_names=["Catalog.Файлы"]), limit=5),
    bounded("get_object_structure", dict(repo="mix", full_name="Catalog.Файлы"), limit=5),
    bounded("read_file", dict(repo="mix", path="a")), bounded("health", {}), bounded(args=dict(repo="nope", regex="x")),
    bounded(args=dict(repo="mini", regex="x")), bounded(args=dict(regex="x")), bounded(args=dict(repo=5, regex="x")),
    bounded(args=dict(repo="mix", repos=["mix"], regex="x")), bounded(args=[]), bounded(args="x"), bounded(args=dict(repo="mix")),
    bounded(args=dict(repo="mix", regex="(")), bounded(args=dict(repo="mix", regex="x", limit=3)),
    bounded(args=dict(repo="mix", regex="load_config", foo=1)), bounded(args=dict(repo="mix", regex=5)),
    bounded(budget=budget(3)), bounded(budget=budget(4097)), bounded(budget=budget(size=2000)), bounded(budget=budget(size=(64 << 20) + 1)),
    bounded(budget=budget(0)), bounded(budget=budget(matches=1)), bounded(budget={}), bounded(budget=budget(-1)),
    bounded(header_budget=budget(101, 1)), bounded(header_budget=budget(0, 0)), bounded(header_budget=budget(1, 300000)),
    bounded(max_response_bytes=0), bounded(max_response_bytes=300), bounded(max_response_bytes=10**9), bounded(max_response_bytes=1500),
    bounded(timeout_ms=0), bounded(timeout_ms=30000), bounded(timeout_ms=30001), bounded(tool=5), bounded(limit="5"),
    ("bounded_search", {}), ("bounded_search", []),
    ("extension", {}), ("extension", dict(tool_name="get_object_structure")), ("extension", dict(tool_name=5, args={})),
    ("extension", dict(tool_name="get_object_structure", args={})), ("extension", dict(tool_name="get_object_structure", args=[])),
    ("extension", dict(tool_name="nope", args=dict(repo="onec"))), ("extension", dict(tool_name="read_file", args=dict(repo="onec"))),
    ("extension", dict(tool_name="get_object_structure", args=dict(repo="nope"))),
    ("extension", dict(tool_name="get_object_structure", args=dict(repo="mini"))),
    ("extension", dict(tool_name="get_object_structure", args=dict(repo="onec", full_name="Catalog.Файлы"))),
    ("extension", dict(tool_name="get_object_structure", args=dict(repo="mix", full_name="Catalog.Файлы"))),
    ("extension", dict(tool_name="get_object_structure", args=dict(repo="onec", full_names=["Catalog.Файлы", "a"]))),
    ("get_stats", {}), ("get_stats", dict(repo=None)), ("get_stats", dict(repo="mix")), ("get_stats", dict(repo="mini")),
    ("get_stats", dict(repo="nope")), ("get_stats", dict(repo=5)), ("get_stats", []), ("health", {}), ("nope", {}), ("", {}),
    ("read_file", dict(repo="mix", path="src/utils.py", line_start=1, line_end=2)), ("read_file", dict(repo="mini", path="a")),
    ("read_file", dict(repo="nope", path="a")), ("read_file", dict(repo="nope")), ("read_file", dict(repo="mix", path=5)),
    ("get_function", dict(repo="mix", name="save")), ("get_function", dict(repo="mix", symbol="save")),
    ("get_function", dict(repo="mix", names=["save"])), ("get_function", dict(repo="mix", name=None)),
    ("get_function", dict(repo="mix", name="save", names=["main"])), ("get_class", dict(repo="mix", name="User")),
    ("grep_code", dict(repo="mix", pattern="a|b")), ("grep_code", dict(repo="mix", regex="load_config", limit=2)),
    ("grep_code", dict(repo="mix")), ("grep_text", dict(repo="mix", regex=" ")), ("grep_text", dict(repo="mix", query="TODO")),
    ("grep_body", dict(repo="mix", query="return", limit=2)), ("git_log", dict(repo="mix")), ("git_log", dict(repo="mix", limit="x")),
    ("git_log", {}), ("git_diff", dict(repo="mini")), ("git_show_file", dict(repo="nope", path="a")),
    ("list_files", dict(repo="mix", limit=3)), ("list_files", dict(repo="mix", glob="*.py", path="src/", limit=3)),
    ("stat_file", dict(repo="mix", path="src/utils.py")), ("search_function", dict(repo="mix", query="load config")),
]


def paths(rows):
    return "".join(f'[[paths]]\nalias = "{alias}"\nip = "{ip}"\nport = {port}\n' for alias, ip, port in rows)


class Machine(Side):
    """Программа: её демон, дальний сервер и сколько угодно ближних."""

    def __init__(self, program, work, name):
        super().__init__(program, work, name, [(HEAD, sorted(LANGUAGES))])
        self.far = self.serve("far", THERE, [("mix", THERE, 1), ("onec", THERE, 1), ("mini", HERE, 1)], ["mix", "onec"])

    def serve(self, name, me, rows, own):
        """`own` — папки в daemon.toml этого сервера."""
        port = free_port()
        self.config(f"{name}-daemon.toml", HEAD, own)
        self.list(name, me, rows)
        self.start("serve", "--transport", "http", "--port", str(port), "--config", str(self.home / f"{name}-daemon.toml"),
                   "--serve-config", str(self.home / f"{name}.toml"))
        for _ in range(200):
            try:
                ask(me, port, "GET", "/cache-stats")
                return port
            except OSError:
                time.sleep(0.05)
        self.stop()
        sys.exit(f"{self.program}: serve не отвечает")

    def list(self, name, me, rows, more=""):
        """Записывает файл за один шаг: слежение не должно увидеть половину."""
        new = self.home / f"{name}.new"
        new.write_text(f'[me]\nip = "{me}"\n{paths(rows)}{more}')
        new.rename(self.home / f"{name}.toml")


def ask(address, port, method, path, body=None, headers=None):
    connection = http.client.HTTPConnection(address, port, timeout=60)
    connection.request(method, path, body=None if body is None else json.dumps(body, ensure_ascii=False).encode(),
                       headers={"Content-Type": "application/json"} if headers is None else headers)
    reply = connection.getresponse()
    out = reply.status, reply.getheader("content-type"), reply.getheader("allow"), reply.read().decode()
    connection.close()
    return out


def washed(value, *ports):
    """Без адресов серверов и текстов, которые пишут разные библиотеки."""
    if isinstance(value, dict):
        return {name: washed(inner, *ports) for name, inner in value.items()}
    if isinstance(value, (list, tuple)):
        return [washed(inner, *ports) for inner in value]
    if not isinstance(value, str):
        return value
    for port in ports:
        value = value.replace(f":{port}/", ":$PORT/")
    value = re.sub(r"( упал: ).*", r"\1…", value)
    value = re.sub(r"^(bounded_search: )(?!bounded_search|tool|repo|неверный|вложен|массов|требует).*", r"\1…", value)
    return re.sub(r"(into the target type: ).*", r"\1…", value)


def without_meta(value):
    if isinstance(value, dict):
        return {name: without_meta(inner) for name, inner in value.items() if name != "_meta"}
    return [without_meta(inner) for inner in value] if isinstance(value, list) else value


class Report:
    def __init__(self):
        self.total, self.wrong = collections.Counter(), collections.Counter()

    def add(self, section, title, was, now):
        self.total[section] += 1
        found = differences(was, now)
        if not found:
            return
        self.wrong[section] += 1
        print(section, title[:300])
        for where, left, right in found[:4]:
            print("   ", where, "\n      оригинал", json.dumps(left, ensure_ascii=False)[:500],
                  "\n      порт    ", json.dumps(right, ensure_ascii=False)[:500])

    def show(self):
        print(f"{'раздел':40} сравнений расхождений")
        for section in self.total:
            print(f"{section:40} {self.total[section]:9} {self.wrong[section]:12}")
        print(f"{'итого':40} {sum(self.total.values()):9} {sum(self.wrong.values()):12}")


def calls(step):
    remote = [case for case in C if case[1].get("repo") in ("mix", "onec")]
    yield from remote[::step]
    for tool, args in ONEC:
        for repo in ("onec", "mix"):
            yield tool, dict(repo=repo, **args)
    for tool, args in SETS:
        for repos in (["mini", "mix", "onec"], ["onec", "mini"], ["*i*"], ["mix", "nope"]):
            yield tool, dict(repos=repos, **args)
    yield from OTHER


def compare_pairs(report, machines, step):
    dead = free_port()
    pairs = {}
    for near in machines:
        for far in machines:
            rows = [("mini", HERE, 1), ("mix", THERE, machines[far].far), ("onec", THERE, machines[far].far), ("gone", THERE, dead)]
            port = machines[near].serve(f"near-{far}", HERE, rows, ["mini", "onec"])
            pairs[near, far] = port, Mcp(port)
    names = {"orig": "оригинал", "port": "порт"}

    def clean(value):
        for machine in machines.values():
            value = moved(value, machine.root)
        return washed(value, dead, *(machine.far for machine in machines.values()))

    lists = {pair: client.rpc("tools/list", {})["result"]["tools"] for pair, (_, client) in pairs.items()}
    for pair, tools in lists.items():
        was = {tool["name"]: tool for tool in lists["orig", "orig"]}
        report.add(f"{names[pair[0]]} -> {names[pair[1]]}", "tools/list", clean(was), clean({tool["name"]: tool for tool in tools}))
    for tool, args in calls(step):
        answers = {pair: clean(of_original(client, tool, args)) for pair, (_, client) in pairs.items()}
        for pair, answer in answers.items():
            if pair != ("orig", "orig"):
                title = f"{tool} {json.dumps(args, ensure_ascii=False)}"
                report.add(f"{names[pair[0]]} -> {names[pair[1]]}", title, answers["orig", "orig"], answer)


def raw(machine, path, body):
    status, kind, allow, text = ask(THERE, machine.far, "POST", path, body)
    keys = None
    try:
        value = without_meta(json.loads(text))
        keys, text = list(key_order(value)), strip(value)
    except ValueError:
        pass
    return washed(moved(dict(status=status, kind=kind, allow=allow, text=text, keys=keys), machine.root), machine.far)


def compare_receivers(report, machines, step):
    for name, body in RAW + C[::step]:
        path = f"/federate/{name}"
        report.add("запросы другой машины", f"{path} {json.dumps(body, ensure_ascii=False)}",
                   *(raw(machine, path, body) for machine in machines.values()))
    for method, path, body, headers in [
        ("GET", "/federate/read_file", None, {}), ("PUT", "/federate/bounded_search", {}, None), ("GET", "/reload", None, {}),
        ("POST", "/federate/read_file", {}, {}), ("POST", "/federate/read_file", {}, {"Content-Type": "text/plain"}),
        ("GET", "/federate/nope", None, {}), ("POST", "/federate/read_file/", {}, None), ("GET", "/federate", None, {}),
    ]:
        answers = [ask(THERE, machine.far, method, path, body, headers) for machine in machines.values()]
        report.add("запросы другой машины", f"{method} {path}", *(washed(answer) for answer in answers))


def compare_reloads(report, machines):
    other, new = ("other", THERE, 9), ("new", "192.0.2.20", 8011)
    base = [("mini", HERE, 1), ("mix", THERE, 5)]
    ports = [machine.serve("edited", HERE, base, ["mini", "onec"]) for machine in machines.values()]
    clients = [Mcp(port) for port in ports]
    for title, me, rows, more in [
        ("без изменений", HERE, base, ""), ("новый", HERE, base + [new], ""), ("два раза подряд", HERE, base + [new], ""),
        ("порт другой машины", HERE, [("mini", HERE, 1), ("mix", THERE, 6), new], ""), ("свой порт", HERE, [("mini", HERE, 2), ("mix", THERE, 6), new], ""),
        ("чужой стал своим", HERE, [("mini", HERE, 1), ("onec", HERE, 1)], ""), ("свой без папки", HERE, base + [("lost", HERE, 1)], ""),
        ("другой адрес", THERE, base, ""), ("[pool]", HERE, base + [other], "[pool]\npool_size = 7\n"),
        ("[pool] по умолчанию", HERE, base, "[pool]\npool_size = 4\nbusy_timeout_ms = 5000\n"),
        ("неверный адрес", HERE, [("a", "x", 1)], ""), ("неизвестная секция", HERE, base, "[zzz]\na = 1\n"),
        ("пусто", HERE, [], ""), ("прежнее", HERE, base, ""),
    ]:
        answers = []
        for machine, port, client in zip(machines.values(), ports, clients):
            machine.list("edited", me, rows, more)
            result = ask(HERE, port, "POST", "/reload")
            state = client.rpc("tools/call", {"name": "health", "arguments": {}})["result"]["content"][0]["text"]
            state = json.loads(state)
            value = dict(status=result[0], kind=result[1], result=json.loads(result[3]), repos=state["mcp"]["repos"], last=state["config_reload"])
            order = list(value["result"])
            for item in (value["result"], value["last"]):
                item.pop("finished_at_unix")
            answers.append(moved(dict(value, order=order), machine.home))
        report.add("перечитывание serve.toml", title, *answers)


def main():
    work, original, port = Path(sys.argv[1]).resolve(), sys.argv[2], sys.argv[3]
    step = int(sys.argv[4]) if len(sys.argv) > 4 else 5
    copy_for_port(work)
    report, machines = Report(), {}
    try:
        for name, program in (("orig", original), ("port", port)):
            machines[name] = Machine(program, work, name)
        compare_receivers(report, machines, step)
        compare_reloads(report, machines)
        compare_pairs(report, machines, step)
    finally:
        for machine in machines.values():
            machine.stop()
    report.show()


if __name__ == "__main__":
    main()
