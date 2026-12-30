#!/usr/bin/env python3
"""Приёмка всех 43 инструментов на мини-базе 1С из tests/mcp_full_acceptance.py.

Исходный скрипт ищет опорные слова во всём ответе, вместе с повтором вопроса, и для некоторых
инструментов хватает любого непустого ответа. Здесь он дополнен, сам файл не изменён.
Аргументы те же:

    python3 rattle/scripts/acceptance.py --binary ПУТЬ/К/bsl-indexer
    python3 rattle/scripts/acceptance.py --url http://127.0.0.1:19003/mcp

То же по stdio — демон и `serve` без HTTP, итог по каждому инструменту:

    python3 rattle/scripts/acceptance.py --stdio ПУТЬ/К/ci_mcp

Проверка самой приёмки — на сервере, который ничего не умеет:

    python3 rattle/scripts/acceptance.py --self-check
"""

import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
import mcp_full_acceptance as base  # noqa: E402

REPO = base.REPO_ALIAS

EXTRA = {
    "get_line_context": {"repo": REPO, "path": base.CODE_FILE, "line": 7},
    "get_node_structure": {"repo": REPO, "name": "ProcessOrder"},
    "posting_map": {"repo": REPO, "object": "Document.SalesOrder"},
    "query_call_sites": {"repo": REPO, "callee": "CalculateTotal"},
    "git_log": {"repo": REPO, "limit": 5},
    "git_changed_files": {"repo": REPO, "from": "HEAD~1", "to": "HEAD"},
    "git_changed_functions": {"repo": REPO, "from": "HEAD~1", "to": "HEAD"},
    "git_changes_by_object": {"repo": REPO, "from": "HEAD~1", "to": "HEAD"},
    "git_diff": {"repo": REPO, "path": base.CODE_FILE, "from": "HEAD~1", "to": "HEAD"},
    "git_show_file": {"repo": REPO, "path": base.CODE_FILE, "rev": "HEAD~1"},
    "search_class": {"repo": REPO, "query": "finished orders", "limit": 10},
    "get_class": {"repo": REPO, "name": "OrderExport", "language": "python"},
    "get_imports": {"repo": REPO, "module": "decimal", "language": "python", "limit": 10},
}

# Папка с программой на Python: в BSL нет ни классов, ни импортов, и без неё три инструмента
# правильно отвечали бы «ничего не найдено» — то же, что и сломанный сервер.
CODE_FILES = {
    "Tools/export.py": """from decimal import Decimal as Money


class OrderExport(BaseExport):
    \"\"\"Writes finished orders.\"\"\"

    def rows(self):
        return [Money(order) for order in self.orders]
""",
}

# Что обязано быть в ответе. Здесь только то, чего нет в самом запросе: иначе проверку прошёл бы сервер,
# который повторяет вопрос и ничего не ищет (acceptance_stub.py).
ANCHORS = {
    "health": ['"repo": "acceptance"'],
    "get_stats": ['"total_functions": 7', '"total_calls": 7', '"status": "ready"'],
    "list_files": ["Documents/SalesOrder/Ext/ObjectModule.bsl | bsl | 3 lines"],
    "stat_file": ['"lines_total": 16', '"exists": true'],
    "read_file": ["Возврат Quantity * Price;", "Acceptance order saved"],
    "search_function": ['"name": "OnOpen"', '"name": "BeforeWrite"'],
    "search_class": ['"name": "OrderExport"'],
    "search_text": ["This repository validates"],
    "find_symbol": [base.CODE_FILE, '"line_start": 5'],
    "get_function": ["SaveOrder();"],
    "get_class": ["Writes finished orders."],
    "get_callers": ['"caller": "ProcessOrder"', '"line": 6'],
    "get_callees": ['"callee": "CalculateTotal"', '"callee": "SaveOrder"'],
    "find_path": ['"found": true', '"line": 6'],
    "get_call_tree": ['"edge_count": 3', "Сообщить"],
    "get_imports": ['"alias": "Money"'],
    "get_file_summary": ['"name": "OnOrderWrite"', '"line_start": 14'],
    "grep_body": ["ProcessOrder (function) L5-8: 6"],
    "grep_code": ["11:     Сообщить("],
    "grep_text": ["3: This repository validates"],
    "get_object_structure": ["СправочникСсылка.Customer", '"name": "Lines"'],
    "get_form_handlers": ['"handler": "OnOpen"'],
    "get_event_subscriptions": ['"name": "OrderWriteSubscription"', '"handler_proc": "OnOrderWrite"'],
    "find_path_bsl": [f"{base.CODE_FILE}::CalculateTotal"],
    "get_data_links": ["AccumulationRegister.Stock", '"from_path": "Lines.Product"'],
    "find_data_path": ['"found": true', '"link_kind": "attr"'],
    "get_register_writers": ["Document.SalesOrder"],
    "get_role_rights": ['"role": "Manager"', '["Read", "Update"]'],
    "search_terms": [f"{base.CODE_FILE}::ProcessOrder"],
    "bsl_sql": ['"rows": [[7]]'],
    "get_object_profile": ["AccumulationRegister.Stock", '"form_name": "OrderForm"'],
    "find_references": ["Document.SalesOrder", '"role_name": "Manager"'],
    "get_dcs_schema": ["Reports/SalesReport/Templates/MainSchema/Ext/Template.xml", '"name": "Sales"'],
    "get_line_context": ['"name": "ProcessOrder"', '"line_end": 8'],
    "get_node_structure": ['"calls_count": 2', base.CODE_FILE],
    "posting_map": ["AccumulationRegister.Stock"],
    "query_call_sites": ['"caller": "ProcessOrder"', '"line": 6'],
    "git_log": ["вторая правка", "первая правка"],
    "git_changed_files": [base.CODE_FILE, '"insertions": 1'],
    "git_changed_functions": ['"name": "ProcessOrder"', '"change": "modified"'],
    # У общего модуля нет описателя, поэтому правка попадает в ungrouped.
    "git_changes_by_object": ["вторая правка", '"ungrouped": {"deletions": 0, "files_changed": 1, "insertions": 1}'],
    "git_diff": ["+    SaveOrder();"],
    "git_show_file": ["Total = CalculateTotal(2, 10);\\nКонецПроцедуры"],
}


def git(repo: Path, *words: str) -> None:
    environment = dict(
        os.environ,
        GIT_AUTHOR_NAME="acceptance",
        GIT_AUTHOR_EMAIL="acceptance@example.invalid",
        GIT_COMMITTER_NAME="acceptance",
        GIT_COMMITTER_EMAIL="acceptance@example.invalid",
        GIT_AUTHOR_DATE="2026-01-01T12:00:00+0000",
        GIT_COMMITTER_DATE="2026-01-01T12:00:00+0000",
        GIT_CONFIG_GLOBAL=os.devnull,
        GIT_CONFIG_NOSYSTEM="1",
    )
    subprocess.run(["git", "-C", str(repo), *words], check=True, env=environment, stdout=subprocess.DEVNULL)


def prepare_fixture(workspace, config_repo_path=None):
    """Мини-база и два коммита: во втором ProcessOrder начинает звать SaveOrder."""
    repo, home = original_prepare(workspace, config_repo_path)
    for relative, content in CODE_FILES.items():
        base.write_text(repo / relative, content)
    module = repo / base.CODE_FILE
    final = module.read_text(encoding="utf-8")
    git(repo, "init", "-q", "-b", "main")
    base.write_text(module, final.replace("    SaveOrder();\n", "", 1))
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", "первая правка, first")
    base.write_text(module, final)
    git(repo, "commit", "-q", "-am", "вторая правка, second")
    return repo, home


def validate_anchor(tool, payload):
    text = json.dumps(payload, ensure_ascii=False, sort_keys=True)
    missing = [anchor for anchor in ANCHORS[tool] if anchor not in text]
    return f"нет в ответе: {missing}" if missing else original_validate(tool, payload)


def check_anchors():
    """Опорные слова есть у каждого инструмента, и ни одного нет в его запросе."""
    arguments = base.tool_arguments()
    assert ANCHORS.keys() == arguments.keys(), ANCHORS.keys() ^ arguments.keys()
    for tool, anchors in ANCHORS.items():
        asked = json.dumps(arguments[tool], ensure_ascii=False, sort_keys=True)
        assert anchors and not any(anchor in asked for anchor in anchors), tool


# История в исходной мини-базе меняет слово в строке, а не вызов: здесь она своя.
base.commit_history = lambda repo: None
original_prepare, original_validate, original_arguments = base.prepare_fixture, base.validate_anchor, base.tool_arguments
base.prepare_fixture = prepare_fixture
base.validate_anchor = validate_anchor
base.tool_arguments = lambda: original_arguments() | EXTRA
base.EXPECTED_TOOLS = base.EXPECTED_TOOLS | EXTRA.keys()
check_anchors()


class Stdio:
    """Сервер MCP на stdin/stdout: одно сообщение — одна строка."""

    def __init__(self, command, env):
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)
        self.last = 0
        self.ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                "clientInfo": {"name": "acceptance", "version": "1"}})
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message):
        self.process.stdin.write(json.dumps(message, ensure_ascii=False).encode() + b"\n")
        self.process.stdin.flush()

    def ask(self, method, params):
        self.last += 1
        self.send({"jsonrpc": "2.0", "id": self.last, "method": method, "params": params})
        while line := self.process.stdout.readline():
            reply = json.loads(line)
            if reply.get("id") == self.last:
                return reply
        raise RuntimeError(f"сервер закрыл stdout, код {self.process.wait()}")


def check_stdio(binary: str) -> int:
    """Все инструменты по одному. Отсутствие инструмента — такой же провал, как неверный ответ."""
    with tempfile.TemporaryDirectory() as folder:
        _, home = prepare_fixture(Path(folder))
        env = dict(os.environ, CODE_INDEX_HOME=str(home))
        daemon = subprocess.Popen([binary, "daemon", "run"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            wait_ready(binary, env)
            return check_tools(Stdio([binary, "serve", "--config", str(home / "daemon.toml")], env))
        finally:
            daemon.terminate()
            daemon.wait()


def wait_ready(binary, env):
    for _ in range(600):
        status = subprocess.run([binary, "daemon", "status", "--json"], env=env, capture_output=True, text=True)
        try:
            if all(path["status"] == "ready" for path in json.loads(status.stdout)["paths"]):
                return
        except ValueError:
            pass
        time.sleep(0.1)
    raise RuntimeError("демон не проиндексировал репозиторий за минуту")


def check_tools(server: Stdio) -> int:
    results, extra, code = call_all(server)
    for name, problem in results.items():
        print("PASS" if problem is None else "FAIL", name, "" if problem is None else str(problem)[:200])
    passed = sum(problem is None for problem in results.values())
    print(f"прошло {passed} из {len(results)}; лишние инструменты: {extra}; код выхода {code}")
    return 0 if passed == len(results) and not extra and code == 0 else 1


def self_check() -> int:
    """Сервер, который ничего не ищет, не должен пройти ни одной проверки."""
    results, _, _ = call_all(Stdio([sys.executable, str(Path(__file__).with_name("acceptance_stub.py"))], os.environ))
    passed = [name for name, problem in results.items() if problem is None]
    print(f"Приёмка слаба, её проходит пустышка: {passed}" if passed else "Пустышка не прошла ни одной проверки приёмки.")
    return 1 if passed else 0


def call_all(server: Stdio):
    """Каждый инструмент по разу: что не так с ответом (None — всё верно), лишние инструменты, код выхода."""
    listed = {tool["name"] for tool in server.ask("tools/list", {})["result"]["tools"]}
    results = {}
    for name, arguments in sorted(base.tool_arguments().items()):
        if name not in listed:
            results[name] = "нет в tools/list"
            continue
        reply = server.ask("tools/call", {"name": name, "arguments": arguments})
        result = reply.get("result", {})
        text = (result.get("content") or [{}])[0].get("text", "")
        try:
            payload = json.loads(text)
        except json.JSONDecodeError:
            payload = text
        if "error" in reply or result.get("isError"):
            results[name] = reply.get("error") or text
        else:
            results[name] = base.response_error(payload) or validate_anchor(name, payload)
    server.process.stdin.close()
    return results, sorted(listed - base.tool_arguments().keys()), server.process.wait(timeout=30)


if __name__ == "__main__":
    if sys.argv[1:] == ["--self-check"]:
        sys.exit(self_check())
    if len(sys.argv) == 3 and sys.argv[1] == "--stdio":
        sys.exit(check_stdio(sys.argv[2]))
    sys.exit(base.main())
