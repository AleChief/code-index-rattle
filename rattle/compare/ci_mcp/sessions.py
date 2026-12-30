#!/usr/bin/env python3
"""Сверка того, что зависит от настроек сервера и от уже отданного сессии: отсев повторной
выдачи, массовый режим, репозиторий по умолчанию, пределы ответа, список инструментов.

    python3 rattle/compare/ci_mcp/sessions.py РАБОЧАЯ_ПАПКА ОРИГИНАЛ ПОРТ [СЛУЧАЙНЫХ_СЕССИЙ]

РАБОЧАЯ_ПАПКА — как у `tools.py`. Обе программы получают одну и ту же последовательность вызовов;
после расхождения сессия продолжается: память об отданном у сторон могла разойтись."""

import json
import random
import sys
import urllib.request
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
from tools import C, HEAD, Side, copy_for_port, differences, moved, of_original  # noqa: E402

LIMIT = "[indexer]\nmax_code_file_size_bytes = 120000\n"
CONFIGS = [
    (HEAD, ["mini", "mix", "onec"]),
    (LIMIT, ["mini", "mix", "onec"]),
    ('[mcp]\nmass_mode_tools = ["get_function"]\ndefault_repo = "mix"\n' + LIMIT, ["mini", "mix", "onec"]),
    ('[mcp]\nmass_mode_tools = ["get_function", "get_class", "nope"]\ndefault_repo = "nope"\n'
     "dedup_enabled = false\n" + LIMIT, ["mini", "mix"]),
    ('[mcp]\ndedup_enabled = false\n[tools]\nenabled = ["get_stats", "search_function", "get_function", "read_file",'
     ' "nope"]\n[cap]\nmax_response_bytes = 3000\nmax_response_bytes_hard = 6000\nmax_function_body_chars = 120\n'
     + LIMIT, ["mini"]),
    ('[mcp]\ndedup_enabled = false\n[cap]\nmax_response_bytes = 0\nmax_response_bytes_hard = 0\n'
     "max_function_body_chars = 0\n" + LIMIT, ["mix"]),
]
RESET, NEW = "/dedup-reset", "новая сессия"
MIX = {"repo": "mix"}


def call(tool, repo="mix", **arguments):
    return tool, {**({"repo": repo} if repo else {}), **arguments}


CASES = [
    # Повторы одного и того же, пересечения, другая сессия и сброс.
    (1, [call("get_callers", function_name="log_event")] * 3
     + [call("get_callers", function_name="log_event", limit=2), NEW, call("get_callers", function_name="log_event"),
        RESET, call("get_callers", function_name="log_event")]),
    (1, [call("search_function", query="handler", limit=3), call("search_function", query="handler", limit=6),
         call("search_function", query="handler", limit=50), call("search_function", query="no_such")]),
    (1, [call("list_files", limit=3), call("list_files", limit=8), call("list_files", path_glob="src/**"),
         call("list_files", path_glob="nope/**")]),
    (1, [call("find_symbol", name="save"), call("find_symbol", "mini", name="save"),
         call("find_symbol", "onec", name="Сохранить"), call("find_symbol", name="save")]),
    (1, [call("grep_text", regex="TODO", limit=5), call("grep_text", regex="TODO", limit=10, context_lines=1),
         call("grep_text", regex="TODO", limit=10), call("grep_code", regex="TODO"), call("grep_code", regex="TODO")]),
    # Наборы репозиториев и одиночные вызовы делят одну память.
    (1, [call("grep_text", None, repos=["mix", "onec"], regex="сумма"), call("grep_text", regex="сумма"),
         call("grep_text", "onec", regex="сумма"), call("grep_text", None, repos=["onec", "mix"], regex="сумма"),
         call("grep_text", None, repos=["*"], regex="сумма")]),
    (1, [call("find_symbol", None, repos=["m*"], name="load_config"), call("find_symbol", None, repos=["*"], name="load_config"),
         call("find_symbol", "mini", name="load_config"), RESET, call("find_symbol", None, repos=["*"], name="load_config")]),
    (1, [call("search_function", None, repos=["*"], query="load"), call("search_function", None, repos=["*"], query="load config"),
         call("search_function", "mini", query="load")]),
    (1, [call("get_function", name="save"), call("get_function", name="save"), call("get_class", name="User"),
         call("get_class", name="User"), call("get_function", names=["save"])]),
    (1, [call("read_file", path="src/utils.py", line_end=5)] * 2 + [call("stat_file", path="src/utils.py")] * 2
     + [call("get_file_summary", path="src/utils.py")] * 2 + [call("get_stats")] * 2 + [("health", {})] * 2
     + [call("get_call_tree", root="main")] * 2 + [call("find_path", **{"from": "main", "to": "log_event"})] * 2
     + [call("get_imports", module="os")] * 2),
    (1, [call("search_text", query="alpha", max_response_bytes=3000), call("search_text", query="alpha", max_response_bytes=3000),
         call("search_text", query="alpha")]),
    # Массовый режим и репозиторий по умолчанию.
    (2, [call("get_function", names=["save", "main", "no_such", "save"]), call("get_function", names=["save", "main"]),
         call("get_function", None, names=["save"]), call("get_function", None, name="main"),
         call("get_class", names=["User"]), call("get_function", names=[]), call("get_function", names="save"),
         call("get_function", names=["save"], name="main"), call("get_function", names=[1]), call("get_function", names=None),
         call("get_function", names=["x"] * 60), call("get_function", names=["huge_function", "handler_005"]),
         call("get_function", names=["save"], path_glob="src/**"), call("get_function", names=["save"], foo=1),
         call("get_function", "nope", names=["save"]), call("get_function", None, repos=["mix", "mini"], names=["load_config"])]),
    (2, [call("get_callers", None, function_name="log_event"), call("get_callers", None, function_name="log_event"),
         call("get_callers", "", function_name="log_event"), ("get_callers", {"repo": None, "function_name": "log_event"}),
         ("get_callers", {"repo": 5, "function_name": "log_event"}), call("search_function", None, query="load"),
         call("find_symbol", None, name="save"), call("get_stats", None), ("health", {}), call("read_file", None, path="a.py")]),
    (3, [call("get_function", names=["save", "main"]), call("get_class", names=["User", "Base", "nope"]),
         call("get_class", names=["User"], limit=1), call("get_function", None, name="save"),
         call("get_callers", None, function_name="save"), call("get_object_structure", names=["x"]),
         call("get_class", "mini", names=["User"]), call("get_function", names=["save", None])]),
    # Разрешённые инструменты и пределы ответа.
    (4, [call("get_function", "mini", name="load_config"), call("get_class", "mini", name="User"), call("nope", "mini"),
         call("search_function", "mini", query="load"), call("read_file", "mini", path="a.py"),
         call("read_file", "mini", path="a.py", max_response_bytes=100000), ("get_stats", {}), call("grep_text", "mini", regex="a"),
         call("health", None)]),
    (5, [call("get_function", name="save"), call("get_function", name="huge_function"), call("search_text", query="alpha"),
         call("read_file", path="docs/long.txt"), call("grep_text", regex="a", max_response_bytes=5000),
         call("get_call_tree", root="main"), call("grep_body", regex="return")]),
]
TABLES = {"search_function", "search_class", "search_text", "find_symbol", "get_callers", "get_callees", "get_imports",
          "list_files", "grep_code", "grep_text", "grep_body", "get_function", "get_class", "get_file_summary"}


def random_cases(count):
    """Случайные сессии: вызовы берутся из небольшого набора, поэтому часто пересекаются."""
    pool = [case for case in C if case[0] in TABLES and case[1].get("path_glob") != "src/broken.py"]
    for number in range(count):
        choice = random.Random(number)
        some = choice.sample(pool, 25)
        steps = []
        for _ in range(60):
            roll = choice.random()
            steps.append(RESET if roll < 0.02 else NEW if roll < 0.04 else choice.choice(some))
        yield 1, steps


def tools_of(client):
    reply = client.rpc("tools/list", {})
    return {tool["name"]: tool for tool in reply["result"]["tools"] if not is_missing(tool["name"])}


def is_missing(name):
    """Инструмент 1С, который ещё переносится."""
    return name == "bsl_sql"


def reset(port):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    request = urllib.request.Request(f"http://127.0.0.1:{port}/dedup-reset", data=b"", method="POST")
    return json.loads(opener.open(request, timeout=30).read())


def report(title, found):
    print(title)
    for where, was, now in found[:4]:
        print("   ", where, "\n      оригинал", json.dumps(was, ensure_ascii=False)[:500],
              "\n      порт    ", json.dumps(now, ensure_ascii=False)[:500])


def run(sides, number, steps, title):
    total = wrong = 0
    clients = [side.connect(side.ports[number]) for side in sides]
    for at, step in enumerate(steps):
        if step == NEW:
            clients = [side.connect(side.ports[number]) for side in sides]
            continue
        total += 1
        if step == RESET:
            left, right = (reset(side.ports[number]) for side in sides)
        else:
            left, right = (moved(of_original(client, *step), side.root) for client, side in zip(clients, sides))
        found = differences(left, right)
        if found:
            wrong += 1
            report(f"{title}, шаг {at}: {json.dumps(step, ensure_ascii=False)[:300]}", found)
    return total, wrong


def main():
    work, original, port = Path(sys.argv[1]).resolve(), sys.argv[2], sys.argv[3]
    count = int(sys.argv[4]) if len(sys.argv) > 4 else 10
    copy_for_port(work)
    sides, total, wrong = [], 0, 0
    try:
        sides = [Side(original, work, "orig", CONFIGS), Side(port, work, "port", CONFIGS)]
        for number in range(len(CONFIGS)):
            left, right = (tools_of(side.clients[number]) for side in sides)
            found = differences(left, right)
            total, wrong = total + 1, wrong + bool(found)
            if found:
                report(f"список инструментов, настройки {number}", found)
        fixed = [(f"сессия {at}", *case) for at, case in enumerate(CASES)]
        fixed += [(f"случайная сессия {at}", *case) for at, case in enumerate(random_cases(count))]
        for title, number, steps in fixed:
            checked, failed = run(sides, number, steps, title)
            total, wrong = total + checked, wrong + failed
    finally:
        for side in sides:
            side.stop()
    print(f"сравнений {total}, расхождений {wrong}")


if __name__ == "__main__":
    main()
