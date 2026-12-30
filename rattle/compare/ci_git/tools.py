"""Ответы инструментов порта против живого сервера оригинала.

    python3 tools.py ОРИГИНАЛ PROBE ДОМ СЕМЯ ЧИСЛО [ИНСТРУМЕНТ...]

ОРИГИНАЛ — `code-index` или `bsl-indexer`, рядом с ним нужен `oracle` (`rattle/oracle`).
ДОМ готовит `repos.py`: в нём `daemon.toml` и `repos.json`. Пояс машины берётся из TZ.

Переменные: ONLY=алиас,... — только эти репозитории; ONEC=1 — репозитории 1С, порт строит
по ним индекс и данные 1С; ENTRY=1 — просить точки входа (нужен работающий демон с тем же
ДОМОМ, иначе оригинал отвечает «индекс ещё не готов»). Язык репозитория демон сам
дописывает в `daemon.toml`, оттуда он и берётся.

Расхождение `git_changed_functions`, при котором исходники разобраны по-разному, — это
расхождение разборщиков (`ci_lang_*`); такие вызовы считаются отдельно.
"""
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import time
import tomllib

import cases
from mcp import Server

NOW = re.compile(r'("resolved_at":"[^"]*?)\d\d:\d\d:\d\d([-+][\d:]+")')
PARTS = ("functions", "changes_outside_functions", "files_skipped")
DERIVED = PARTS + ("page", "files_skipped_total", "functions_total", "shown", "by_change", "from", "to")


def functions_of(declarations):
    out = []
    for d in declarations:
        name = "None" if d["qualified_name"] is None else 'Some("%s")' % d["qualified_name"]
        out.append("%s|%s|%d|%d;" % (d["name"], name, d["line_start"], d["line_end"]))
    return "".join(out)


class Judge:
    def __init__(self, oracle, probe, folder):
        self.oracle, self.probe, self.folder = oracle, probe, folder

    def same_parse(self, f, rev, path, shown):
        """Одинаково ли разбирают файл порт и оригинал. Старую версию переименованного
        файла оба разбирают языком нового имени."""
        raw = subprocess.run(["git", "-C", f.at, "show", f"{rev}:{path if f.bare else './' + path}"], env=cases.ENV, capture_output=True)
        if raw.returncode or b"\0" in raw.stdout[:8000]:
            return True
        name = os.path.join(self.folder, shown)
        os.makedirs(os.path.dirname(name), exist_ok=True)
        with open(name, "wb") as out:
            out.write(raw.stdout)
        seen = subprocess.run([self.oracle, name], env=cases.ENV, capture_output=True).stdout
        if not seen:
            return True
        want = functions_of(json.loads(seen.splitlines()[0])["functions"])
        got = subprocess.run([self.probe, "decls"], input=name.encode(), env=cases.ENV, capture_output=True).stdout.decode()
        return want == got.strip("\n")

    def reasons(self, f, want, got):
        """Файлы и поля, которые различаются не из-за разбора исходника."""
        try:
            want, got = json.loads(want), json.loads(got)
        except ValueError:
            return ["ответ целиком"]
        if "functions" not in want or "functions" not in got:
            return ["ответ целиком"]
        if want["truncated"] or got["truncated"]:
            return ["обрезано"]
        sides = []
        for answer in (want, got):
            files = {}
            for part in PARTS:
                for item in answer[part]:
                    files.setdefault(item["path"], []).append(item)
            sides.append(files)
        out = []
        unlike = sides[0] != sides[1]
        for path in sorted(set(sides[0]) | set(sides[1])):
            first, second = sides[0].get(path, []), sides[1].get(path, [])
            if first == second:
                continue
            old = next((item["old_path"] for item in first + second if "old_path" in item), path)
            if self.same_parse(f, want["to"]["hash"], path, path) and self.same_parse(f, want["from"]["hash"], old, path):
                out.append(path)
        # Обход к точкам входа начинается с найденных функций.
        skip = DERIVED + (("entry_points",) if unlike and not out else ())
        return out + ["поле " + k for k in want if k not in skip and want[k] != got.get(k)]


def main():
    original, probe, home = (os.path.abspath(p) for p in sys.argv[1:4])
    seed, count = int(sys.argv[4]), int(sys.argv[5])
    tools = sys.argv[6:] or cases.TOOLS
    only = os.environ.get("ONLY", "").split(",") if os.environ.get("ONLY") else None
    with open(home + "/repos.json") as source:
        repos = {r[0]: r for r in json.load(source) if not only or r[0] in only}
    facts = {alias: cases.Facts(*r) for alias, r in repos.items()}
    maker = cases.Cases(list(facts.values()), random.Random(seed), bool(os.environ.get("ENTRY")))
    with open(home + "/daemon.toml", "rb") as source:
        languages = {r["alias"]: r.get("language", "") for r in tomllib.load(source)["paths"]}
    server = Server([original, "serve", "--config", home + "/daemon.toml"], home)

    def start(*args):
        return subprocess.Popen([probe, *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=cases.ENV)

    own = {alias: start("serve1c", r[1]) for alias, r in repos.items()} if os.environ.get("ONEC") else {}
    common = None if own else start("serve")
    scratch = tempfile.TemporaryDirectory()
    judge = Judge(original.rsplit("/", 1)[0] + "/oracle", probe, scratch.name)
    stats, spent, slow, shown = {}, [0, 0], [], 0
    for n in range(count):
        tool = tools[n % len(tools)]
        args = maker.make(tool)
        alias = args.get("repo")
        t0 = time.time()
        reply = server.call(tool, args)
        t1 = time.time()
        # Отказ до выбора репозитория и чужой алиас — дело сервера, а не инструментов.
        if "error" in reply or (isinstance(alias, str) and alias not in repos):
            continue
        repo = repos[alias] if isinstance(alias, str) else next(iter(repos.values()))
        want, is_error = reply["result"]["content"][0]["text"], bool(reply["result"].get("isError"))
        port = common or own[repo[0]]
        request = {"root": repo[1], "git_path": repo[2], "alias": repo[0], "tool": tool, "args": args, "language": languages.get(repo[0], "")}
        port.stdin.write(json.dumps(request).encode() + b"\n")
        port.stdin.flush()
        line = port.stdout.readline()
        if not line:
            sys.exit(f"порт упал: {tool} {json.dumps(args, ensure_ascii=False)}")
        answer = json.loads(line)
        t2 = time.time()
        spent = [spent[0] + t1 - t0, spent[1] + t2 - t1]
        slow.append((t2 - t1, t1 - t0, tool, json.dumps(args, ensure_ascii=False)[:200]))
        want, got = (cases.without_page_call(NOW.sub(r"\1…\2", text)) for text in (want, answer["text"]))
        s = stats.setdefault(tool, {"вызовов": 0, "отказов": 0, "расхождений": 0, "разбор": 0, "обрезано": 0})
        s["вызовов"] += 1
        s["отказов"] += is_error or '"error"' in want[:60]
        if want == got and is_error == answer["is_error"]:
            continue
        if tool == "git_changed_functions":
            why = judge.reasons(facts[repo[0]], want, got)
            if not why or why == ["обрезано"]:
                s["обрезано" if why else "разбор"] += 1
                continue
            print("ПРИЧИНА", why, json.dumps(args, ensure_ascii=False)[:300])
        s["расхождений"] += 1
        shown += 1
        if shown <= 12:
            at = next((i for i, (x, y) in enumerate(zip(want, got)) if x != y), min(len(want), len(got)))
            print("РАЗНИЦА", tool, json.dumps(args, ensure_ascii=False)[:400])
            print("  ориг:", want[max(0, at - 80):at + 200])
            print("  порт:", got[max(0, at - 80):at + 200], flush=True)
    server.close()
    for port in [common, *own.values()]:
        if port:
            port.stdin.close()
    print("TZ", os.environ.get("TZ"), "семя", seed, "время оригинала и порта %.0f и %.0f с" % tuple(spent))
    for tool, s in stats.items():
        print(" ", tool, s)
    for port_time, original_time, tool, args in sorted(slow, reverse=True)[:2]:
        print("  медленно: порт %.2f, оригинал %.2f, %s %s" % (port_time, original_time, tool, args))


main()
