#!/usr/bin/env python3
"""Листание до конца: сумма страниц каждого списочного инструмента равна полному ответу.

    python3 -I rattle/compare/ci_mcp/pages.py ПРОГРАММА РАБОЧАЯ_ПАПКА АЛИАС=ПАПКА=ЯЗЫК... [--only ИНСТРУМЕНТ,...] [--seconds 60]

Каждый запрос идёт с разными `limit` и `max_response_bytes`, и продолжается ровно тем вызовом, который назван в `next_call`, пока он
есть. Строки страниц складываются и сравниваются с самым длинным ответом: пропуск, повтор, другой порядок и продолжение, которое
не продолжает, — ошибки. Папок несколько — так же проверяется поиск по набору `repos`.
Карта (`tools/map/cimap/pages.py`) листает свой стенд с известным содержимым и одним пределом; здесь — любые готовые папки, все
пределы и наборы. Имена для запросов берутся из самого индекса. Папки не меняются: индексы лежат в РАБОЧЕЙ_ПАПКЕ.
На большом репозитории все листания в минуту не укладываются: сначала идёт по одному на инструмент, дальше вперемешку, пока
не выйдет время (`--seconds`, отсчёт с готового индекса); сколько не успели, сказано в итоге. Код 1 — хоть одно расхождение."""
import atexit, collections, json, os, random, re, subprocess, sys, time
from pathlib import Path

sys.dont_write_bytecode = True


def option(name, default):
    if name not in sys.argv:
        return default
    at = sys.argv.index(name)
    value = sys.argv[at + 1]
    del sys.argv[at:at + 2]
    return value


ONLY = set(filter(None, option("--only", "").split(",")))
SECONDS = float(option("--seconds", "60"))
PROGRAM, WORK = str(Path(sys.argv[1]).resolve()), Path(sys.argv[2]).resolve()
REPOS = [word.split("=") for word in sys.argv[3:]]
LIMITS = (1, 2, 7, 50, 500)
BYTES = (1500, 3000, 8000, 48000)
# Длиннее листание не идёт: показанное тогда сверяется с началом полного списка.
MOST_PAGES = 40
# Полный список тоже не бесконечен: дальше этого сверяется только начало.
WHOLE_PAGES = 100
# И одно листание не занимает больше стольких секунд.
WALK_SECONDS = 3
# Набор с таким числом строк у одного репозитория малыми пределами не листается.
MANY = 200
# Списков в ответе несколько, и страница несёт кусок каждого: по началу их не сверить.
SEVERAL = ("find_symbol", "get_file_summary", "get_object_profile", "get_data_links")
# `limit` у них значит не размер страницы или обязан быть меньше.
FIXED = ("get_object_structure", "read_file")
# Полный ответ у них другой формы, чем страницы: сверяется число записей `items` с `total`.
SHAPES = ("get_form_handlers", "get_object_profile")
# Свой потолок `limit`: больше — явный отказ.
MOST_LIMIT = {"get_object_structure": 50, "get_role_rights": 100}
SETS = ("find_symbol", "grep_code", "grep_text", "list_files", "get_object_structure")


class Server:
    def __init__(self):
        home = WORK / "pages-home"
        home.mkdir(parents=True, exist_ok=True)
        text = "[daemon]\nhttp_port = 0\n[mcp]\ndedup_enabled = false\n"
        for alias, folder, language in REPOS:
            text += f'[[paths]]\npath = "{Path(folder).resolve()}"\nalias = "{alias}"\nlanguage = "{language}"\ngit = true\n'
        config = home / "daemon.toml"
        config.write_text(text)
        env = dict(os.environ, CODE_INDEX_HOME=str(home), CODE_INDEX_DATA_DIR=str(WORK / "pages-data"))
        log = open(home / "out.log", "a")
        self.daemon = subprocess.Popen([PROGRAM, "daemon", "run"], env=env, stdout=log, stderr=log)
        atexit.register(self.daemon.terminate)
        for _ in range(3000):
            done = subprocess.run([PROGRAM, "daemon", "status", "--json"], env=env, capture_output=True, text=True)
            try:
                paths = json.loads(done.stdout)["paths"]
                if paths and all(path["status"] == "ready" for path in paths):
                    break
            except (ValueError, KeyError):
                pass
            time.sleep(0.1)
        self.process = subprocess.Popen([PROGRAM, "serve", "--config", str(config)], env=env, stdin=-1, stdout=-1, stderr=log, text=True)
        self.ask("initialize", {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})
        atexit.register(self.process.terminate)
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        self.calls, self.spent, self.slowest = 0, collections.Counter(), (0, "", {})
        # Листать историю есть смысл, если она не короче сорока коммитов.
        self.git = {alias: subprocess.run(["git", "-C", folder, "rev-parse", "HEAD~40"], capture_output=True).returncode == 0 for alias, folder, _ in REPOS}

    def send(self, message):
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()

    def ask(self, method, params):
        self.send({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
        return json.loads(self.process.stdout.readline())

    def call(self, tool, args):
        self.calls += 1
        start = time.monotonic()
        answer = self.ask("tools/call", {"name": tool, "arguments": args})
        spent = time.monotonic() - start
        self.spent[tool] += spent
        if spent > self.slowest[0]:
            self.slowest = (spent, tool, args)
        if "error" in answer:
            return {"error": answer["error"]["message"]}, 0
        text = answer["result"]["content"][0]["text"]
        try:
            return json.loads(text), len(text.encode())
        except ValueError:
            return {"error": text}, 0

    def stop(self):
        self.process.stdin.close()
        self.process.wait(20)
        self.daemon.terminate()
        self.daemon.wait(20)


def parse(call):
    """`tool(a='x', b=1)` -> инструмент и аргументы: так вызов прочтёт клиент."""
    tool, rest = call.split("(", 1)
    rest, args = rest[:-1], {}
    decoder = json.JSONDecoder()
    while rest:
        key, rest = rest.split("=", 1)
        if rest[0] == "'":
            # Апостроф внутри значения порт не пишет: кавычки тогда двойные.
            value, rest = rest[1:].split("'", 1)
        elif rest[0] == '"' and '\\"' in rest:
            # Оба вида кавычек внутри: значение записано строкой JSON.
            value, end = decoder.raw_decode(rest)
            rest = rest[end:]
        elif rest[0] == '"':
            raw = re.match(r'"(.*?)"(?=, \w+=|$)', rest, re.S)
            value, rest = raw.group(1), rest[raw.end():]
        else:
            value, end = decoder.raw_decode(rest)
            rest = rest[end:]
        args[key] = value
        rest = rest.removeprefix(", ")
    return tool, args


SKIP = {"page", "file_annotations", "ambiguous_name", "search_usage", "header_usage", "columns", "unknown_params", "warnings", "files_skipped", "other_category", "tree", "sections", "available_sections", "sample"}


def rows(payload):
    """Строки ответа: элементы его списков вместе с названием списка."""
    out = []

    def walk(value, name):
        if isinstance(value, list):
            out.extend((name, json.dumps(item, ensure_ascii=False, sort_keys=True)) for item in value)
        elif isinstance(value, dict):
            for key, inner in value.items():
                if key not in SKIP:
                    walk(inner, f"{name}.{key}" if name else key)

    result = payload.get("result", payload)
    if isinstance(result, dict) and isinstance(result.get("content"), str):
        return [("content", line) for line in result["content"].splitlines()]
    walk(result, "")
    return out


def page_of(payload):
    """Блок страницы: рядом с данными или внутри них."""
    result = payload.get("result")
    return payload.get("page") or (result.get("page") if isinstance(result, dict) else None) or {}


class Walk:
    """Листание до конца. `is_cut` — оборвано: вышло `most` страниц или `seconds` секунд. `is_short` — ответ сам сказал, что опустил
    часть секций."""

    def __init__(self, server, tool, args, most=10**6, seconds=10**6):
        self.server, self.rows, self.pages, self.bad, self.total = server, [], 0, [], None
        self.most, self.end, self.is_cut, self.is_short = most, time.monotonic() + seconds, False, False
        self.follow(tool, args)

    def follow(self, tool, args):
        seen = set()
        while True:
            key = json.dumps([tool, args], sort_keys=True)
            if key in seen:
                self.bad.append(f"листание зациклилось: {tool} {args}")
                return
            if self.pages >= self.most or self.pages and time.monotonic() > self.end:
                self.is_cut = True
                return
            seen.add(key)
            payload, _ = self.server.call(tool, args)
            self.pages += 1
            result = payload.get("result")
            error = payload.get("error") or (isinstance(result, dict) and result.get("error"))
            if error:
                self.bad.append(f"отказ на странице {self.pages}: {tool} {args}: {str(error)[:200]}")
                return
            here = rows(payload)
            self.rows += here
            page = page_of(payload)
            self.is_short |= bool(payload.get("response_sections_omitted"))
            if self.total is None:
                self.total = page.get("total")
            cut = payload.get("truncated") or (isinstance(result, dict) and result.get("truncated"))
            if page.get("has_more") and not page.get("next_call"):
                self.bad.append(f"has_more без next_call: {tool} {args}")
            if cut and not page.get("next_call"):
                self.bad.append(f"truncated без next_call: {tool} {args}")
            if page.get("note"):
                self.bad.append(f"note: {page['note']}") if "пропущена" in page["note"] else None
            # Списков бывает два, и второй продолжается своим вызовом.
            if page.get("also_next_call"):
                self.follow(*parse(page["also_next_call"]))
            if not page.get("next_call"):
                return
            tool, args = parse(page["next_call"])


def names_of(server, alias, language):
    """Частые и редкие имена самого индекса."""
    files, _ = server.call("list_files", {"repo": alias, "limit": 100000, "language": language})
    files = [line.split(" | ") for line in files["result"]]
    files.sort(key=lambda parts: -int(parts[2].split()[0]))
    functions, classes, callees = collections.Counter(), collections.Counter(), collections.Counter()
    for path, *_ in files[:25] + files[len(files) // 2:len(files) // 2 + 15]:
        summary, _ = server.call("get_file_summary", {"repo": alias, "path": path, "list": True})
        for item in (summary.get("result") or {}).get("items", []):
            if item["kind"] in ("class", "function") and item["name"]:
                (classes if item["kind"] == "class" else functions)[item["name"]] += 1
    for name, _ in functions.most_common(40):
        found, _ = server.call("get_callees", {"repo": alias, "function_name": name, "limit": 300})
        callees.update(row["callee"] for row in found.get("result", []))
    pick = lambda counter, most: [name for name, _ in counter.most_common(most)]
    return pick(functions, 3), pick(classes, 2), pick(callees, 3), [files[0][0], files[len(files) // 2][0]], text_files(server, alias)


def text_files(server, alias):
    """Самый большой файл, который `read_file` отдаёт без диапазона, и средний."""
    files, _ = server.call("list_files", {"repo": alias, "limit": 100000})
    folder = next(folder for name, folder, _ in REPOS if name == alias)
    files = sorted(((Path(folder) / line.split(" | ")[0]).stat().st_size, line.split(" | ")[0]) for line in files["result"])
    small = [path for size, path in files if size < 1_500_000]
    return [small[-1], small[len(small) // 2]]


def cases(server, alias, language):
    functions, classes, callees, paths, texts = names_of(server, alias, language)
    word = (re.findall(r"[A-Za-zА-Яа-яёЁ]+", functions[0]) or ["a"])[0] if functions else "a"
    name = functions[0] if functions else "main"
    out = [("list_files", {}), ("list_files", {"language": language}), ("list_files", {"pattern": "**/*.*"})]
    out += [(tool, {"query": query}) for tool in ("search_function", "search_class", "search_text") for query in (word, "get", "for", "для")]
    out += [(tool, {"name": one}) for tool in ("find_symbol", "get_function", "get_class") for one in functions + classes]
    out += [("get_callers", {"function_name": one}) for one in callees] + [("get_callees", {"function_name": one}) for one in functions]
    out += [("get_call_tree", {"root": one, "direction": way}) for one in functions[:2] for way in ("callees", "callers")]
    out += [("get_call_tree", {"root": one, "direction": "callers", "max_depth": 2}) for one in callees[:1]]
    out += [("grep_code", {"regex": "return|Возврат"}), ("grep_code", {"regex": "\\w+'|\"\\s*\\)$"}), ("grep_text", {"regex": "a"}), ("grep_body", {"regex": "return|Возврат"}), ("grep_body", {"pattern": word})]
    out += [("get_file_summary", {"path": path, "list": True}) for path in paths] + [("get_file_summary", {"path": path}) for path in paths]
    out += [("get_imports", {"path": path}) for path in paths] + [("get_imports", {"module": module}) for module in ("os", "java", "fmt", "util")]
    out += [*((tool, {"from": "HEAD~40"}) for tool in ("git_changed_files", "git_changed_functions", "git_changes_by_object") if server.git[alias]), *([("git_log", {})] if server.git[alias] else []), *(("read_file", {"path": path}) for path in texts)]
    if language == "bsl":
        busy, _ = server.call("bsl_sql", {"repo": alias, "sql": "select full_name from metadata_objects where full_name like 'Catalog.%' limit 3"})
        objects = [row[0] for row in busy["result"]["rows"]]
        registers, _ = server.call("bsl_sql", {"repo": alias, "sql": "select full_name from metadata_objects where full_name like '%Register.%' limit 2"})
        documents, _ = server.call("bsl_sql", {"repo": alias, "sql": "select full_name from metadata_objects where full_name like 'Document.%' limit 2"})
        roles, _ = server.call("bsl_sql", {"repo": alias, "sql": "select name from metadata_objects where full_name like 'Role.%' limit 2"})
        out += [("bsl_sql", {"sql": "select f.path, n.line_start, n.name from functions n join files f on f.id = n.file_id order by 1, 2, 3"}), ("search_terms", {"query": word}), ("query_call_sites", {"callee": callees[0]})]
        out += [("get_object_structure", {"name_like": "%а%"}), ("get_object_structure", {"name_like": "%а%", "names_only": True}), ("get_event_subscriptions", {})]
        for one in objects:
            out += [(tool, {"object": one}) for tool in ("find_references", "get_data_links")] + [("get_object_profile", {"full_name": one}), ("get_object_structure", {"full_name": one}), ("get_form_handlers", {"owner_full_name": one}), ("get_role_rights", {"object": one})]
        out += [("get_register_writers", {"object": row[0]}) for row in registers["result"]["rows"]] + [("posting_map", {"object": row[0]}) for row in documents["result"]["rows"]]
        out += [("get_role_rights", {"role": row[0]}) for row in roles["result"]["rows"]]
    return [(tool, args) for tool, args in out if not ONLY or tool in ONLY]


def variants(tool, accepts):
    yield {}
    size = "max_nodes" if tool == "get_call_tree" else "limit"
    if size in accepts:
        for limit in LIMITS:
            if limit <= MOST_LIMIT.get(tool, limit):
                yield {size: limit}
    if "max_response_bytes" in accepts and tool not in ("find_symbol", "grep_code", "grep_text", "list_files"):
        for limit in BYTES:
            yield {"max_response_bytes": limit}
            if size in accepts:
                yield {size: 7, "max_response_bytes": limit}


def difference(want, got):
    # Порядок важен внутри своего списка: виды находок `find_symbol` листаются одним смещением.
    want, got = sorted(want, key=lambda row: row[0]), sorted(got, key=lambda row: row[0])
    if want == got:
        return ""
    lost, extra = collections.Counter(want) - collections.Counter(got), collections.Counter(got) - collections.Counter(want)
    if not lost and not extra:
        return "порядок строк другой"
    show = lambda rows: " ".join(str(row)[:160] for row in list(rows)[:2])
    return f"потеряно {sum(lost.values())}: {show(lost)}; лишних {sum(extra.values())}: {show(extra)}"


def sets(server, bases, end):
    """Поиск по набору: строки каждого репозитория вместе с его продолжением — те же, что у одиночного вызова. Группа без
    продолжения обязана сказать, что показала не всё. Возвращает числа наборов, ошибок и пропущенных запросов."""
    aliases, asked, bad, silent, left = [alias for alias, _, _ in REPOS], 0, 0, 0, 0
    for tool, base in bases:
        if time.monotonic() > end:
            left += 1
            continue
        whole = {alias: Walk(server, tool, {"repo": alias, **base}).rows for alias in aliases}
        for variant in [{}, *({"limit": limit} for limit in (1, 7, 60, 500)), *({"max_response_bytes": size} for size in (6000, 20000, 60000)), {"limit": 40, "max_response_bytes": 15000}]:
            if variant.get("limit", MANY) < 50 and "max_response_bytes" not in variant and max(map(len, whole.values())) > MANY:
                continue
            asked += 1
            args = {"repos": aliases, **base, **variant}
            if "limit" in args:
                args["limit"] = min(args["limit"], MOST_LIMIT.get(tool, args["limit"]))
            payload, _ = server.call(tool, args)
            found, groups = [], (payload.get("result") or {}).get("repos") or []
            if [group["repo"] for group in groups] != aliases:
                # Самый малый предел не вмещает и пустого ответа: отказ это называет.
                found = [] if "max_response_bytes" in str(payload.get("error")) else [f"вместо групп {str(payload)[:200]}"]
            is_all = True
            for group in groups:
                alias, inner = group["repo"], group.get("payload") or {}
                here, page = rows(inner), page_of(inner)
                if "error" in inner:
                    is_all = False
                    continue
                if page.get("next_call"):
                    is_all = False
                    walk = Walk(server, *parse(page["next_call"]))
                    here, found = here + walk.rows, found + walk.bad
                elif group.get("next_call"):
                    # Вызов рядом с `repo` начинает список сначала: в нём есть и строки самой группы.
                    is_all = False
                    walk = Walk(server, *parse(group["next_call"]))
                    lost = collections.Counter(here) - collections.Counter(walk.rows)
                    here, found = walk.rows, found + walk.bad + ([f"{alias}: вызов сначала теряет {list(lost)[:2]}"] if lost else [])
                elif group["status"] != "ok":
                    # Продолжения уступают место данным: тогда группа обязана назвать себя неполной.
                    is_all, silent = False, silent + 1
                    lost = collections.Counter(here) - collections.Counter(whole[alias])
                    found += [f"{alias}: строк нет в полном ответе: {list(lost)[:2]}"] if lost else []
                    continue
                diff = difference(whole[alias], here)
                found += [f"{alias} ({group['status']}): {len(here)} строк вместо {len(whole[alias])}: {diff}"] if diff else []
            if groups and payload["result"]["complete"] != is_all:
                found.append(f"complete={payload['result']['complete']}, а группы: {[group['status'] for group in groups]}")
            if found:
                bad += 1
                print(f"набор: {tool} {json.dumps(args, ensure_ascii=False)}: " + "; ".join(found)[:900], flush=True)
    print(f"наборов {asked}, расхождений {bad}; неполных групп без готового продолжения {silent}")
    return asked, bad, left


def compare(tool, args, whole, walk):
    """Чем листание `walk` отличается от списка самыми крупными страницами `whole`."""
    found = list(dict.fromkeys(walk.bad + whole.bad))
    if tool in SHAPES:
        items = [row for name, row in walk.rows if name == "items"]
        is_whole = not items or walk.is_cut or walk.total in (None, len(items)) and len(items) == len(set(items))
        return found + ([] if is_whole else [f"total {walk.total}, а записей {len(items)}, разных {len(set(items))}"])
    if walk.is_short or whole.is_short:
        # Опущенные секции ответ назвал сам, а записи без них короче: построчно не сверить.
        return found
    if walk.is_cut or whole.is_cut:
        most = min(len(walk.rows), len(whole.rows))
        if tool not in SEVERAL and walk.rows[:most] != whole.rows[:most]:
            found.append("начало списка другое: " + difference(whole.rows[:most], walk.rows[:most]))
        return found
    if difference(whole.rows, walk.rows):
        found.append(f"{len(walk.rows)} строк вместо {len(whole.rows)}: {difference(whole.rows, walk.rows)}")
    # Там, где списков несколько, страница считается по самому длинному из них.
    counted = tool not in SEVERAL or tool == "get_file_summary" and args.get("list")
    if counted and walk.total is not None and walk.total != len(walk.rows):
        found.append(f"total {walk.total}, а строк {len(walk.rows)}")
    return found


def in_turn(jobs):
    """Сначала по одному заданию на инструмент, остальные вперемешку; порядок от запуска к запуску один."""
    random.Random(1).shuffle(jobs)
    first = {tool: (tool, base, variant) for tool, base, variant in jobs}
    return [*first.values(), *(job for job in jobs if job not in first.values())]


def main():
    server, bad, cut, done, turned, common = Server(), 0, 0, collections.Counter(), set(), []
    accepts = {tool["name"]: set(tool["inputSchema"].get("properties", {})) for tool in server.ask("tools/list", {})["result"]["tools"]}
    end, jobs, wholes = time.monotonic() + SECONDS, [], {}
    for alias, _, language in REPOS:
        for tool, base in cases(server, alias, language):
            if tool == "get_role_rights" and "object" in base:
                # Права на объект отдаются без `limit`: с ним — явный отказ.
                jobs += [(tool, {"repo": alias, **base}, {"max_response_bytes": size}) for size in BYTES]
                continue
            if tool in SETS and (tool, base) not in common:
                common.append((tool, base))
            jobs += [(tool, {"repo": alias, **base}, variant) for variant in variants(tool, accepts[tool])]
    # Наборам остаётся треть времени.
    stop, left = end - (SECONDS / 3 if len(REPOS) > 1 else 0), 0
    for tool, base, variant in in_turn(jobs):
        if time.monotonic() > stop:
            left += 1
            continue
        key = json.dumps([tool, base], sort_keys=True)
        if key not in wholes:
            # Самыми крупными страницами: с этим списком сравниваются остальные.
            size = "max_nodes" if tool == "get_call_tree" else "limit"
            wholes[key] = Walk(server, tool, {**base, size: MOST_LIMIT.get(tool, 500)} if size in accepts[tool] and tool not in FIXED and "object" not in base else base, WHOLE_PAGES, WALK_SECONDS)
        args = {**base, **variant}
        walk = Walk(server, tool, args, MOST_PAGES, WALK_SECONDS)
        done[tool] += 1
        cut += walk.is_cut
        if walk.pages > 1:
            turned.add(tool)
        found = compare(tool, args, wholes[key], walk)
        if tool == "read_file" and not walk.is_cut:
            folder = next(folder for alias, folder, _ in REPOS if alias == args["repo"])
            on_disk = [("content", line) for line in (Path(folder) / args["path"]).read_text("utf-8-sig", errors="replace").splitlines()]
            if [(name, line.lstrip("\ufeff")) for name, line in walk.rows] != on_disk:
                found.append(f"с диска {len(on_disk)} строк, прочитано {len(walk.rows)}")
        if found:
            bad += 1
            print(f"{tool} {json.dumps(args, ensure_ascii=False)} ({walk.pages} стр.): " + "; ".join(found)[:900], flush=True)
    asked, wrong, unasked = sets(server, common, end) if len(REPOS) > 1 else (0, 0, 0)
    bad += wrong
    print(f"{server.calls} вызовов, наборов {asked}, листаний {sum(done.values())} (оборвано на {MOST_PAGES} страницах или {WALK_SECONDS} с: {cut}) по {len(done)} инструментам: {dict(done)}; расхождений {bad}")
    # Нечего листать — не проверено: об этом сказано прямо.
    print(f"без второй страницы: {sorted(set(done) - turned) or 'нет'}")
    if left or unasked:
        print(f"не успели за {SECONDS:.0f} с: листаний {left}, наборов {unasked}; инструменты совсем без листаний: {sorted({job[0] for job in jobs} - set(done)) or 'нет'}")
    print("секунд по инструментам: " + ", ".join(f"{tool} {spent:.1f}" for tool, spent in server.spent.most_common(8)) + f"; самый долгий вызов {server.slowest[0]:.1f} с: {server.slowest[1]} {server.slowest[2]}")
    server.stop()
    sys.exit(1 if bad else 0)


main()
