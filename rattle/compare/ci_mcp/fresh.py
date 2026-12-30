"""Правки под живым демоном против индекса, построенного заново. Нужна одна программа, порт или оригинал.

    python3 fresh.py ПРОГРАММА ИМЯ:ЯЗЫК:ПАПКА,... ШАГОВ ЗЕРНО [РАБОЧАЯ_ПАПКА]

Папки копируются, демон и сервер работают всё время. Правки: новые, удалённые, переименованные, обрезанные файлы, файл на месте папки и
наоборот, текст, ставший двоичным, правки внутри XML, удалённый и вернувшийся Configuration.xml, коммиты, kill -9 посреди работы. После
каждого шага та же папка копируется без индекса, над копией запускается вторая пара программ, и обе отвечают на одни вызовы: у папки 1С
это все таблицы `bsl_sql` целиком. STRICT=0 не сверяет порядок строк и номера: у оригинала они зависят от истории правок."""
import atexit, collections, http.client, json, os, random, shutil, signal, socket, subprocess, sys, tempfile, time
sys.dont_write_bytecode = True
signal.signal(signal.SIGTERM, lambda *a: sys.exit(1))
PROGRAM = os.path.abspath(sys.argv[1]); REPOS = [r.split(":") for r in sys.argv[2].split(",")]; STEPS, SEED = int(sys.argv[3]), int(sys.argv[4])
STRICT = os.environ.get("STRICT") != "0"
W = tempfile.mkdtemp(prefix=f"fresh-{SEED}-", dir=sys.argv[5] if len(sys.argv) > 5 else None); atexit.register(shutil.rmtree, W, True)
GIT = ["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]
DATE = dict(os.environ, GIT_AUTHOR_DATE="2026-01-01T00:00:00Z", GIT_COMMITTER_DATE="2026-01-01T00:00:00Z")
rnd = random.Random(SEED)


def free():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0)); return s.getsockname()[1]


class Side:
    """Демон и сервер над папками из `root`."""
    def __init__(self, base):
        self.home, self.root, self.port = base + "/home", base + "/repos", free()
        os.makedirs(self.home)
        text = '[daemon]\nhttp_host = "127.0.0.1"\nhttp_port = 0\n[mcp]\ndedup_enabled = false\nmax_response_tokens = 0\n[cap]\ncap_enabled = false\n'
        for alias, language, _ in REPOS:
            text += f'[[paths]]\npath = "{self.root}/{alias}"\nalias = "{alias}"\nlanguage = "{language}"\ngit = true\n'
        open(self.home + "/daemon.toml", "w").write(text)
        self.env = dict(os.environ, CODE_INDEX_HOME=self.home, HOME=self.home, GIT_CONFIG_GLOBAL=os.devnull); self.log = open(self.home + "/out.txt", "a")

    def start(self, *words):
        p = subprocess.Popen([PROGRAM, *words], env=self.env, stdout=self.log, stderr=self.log); atexit.register(p.kill); return p

    def up(self):
        self.daemon = self.start("daemon", "run"); self.ready()
        self.server = self.start("serve", "--transport", "http", "--port", str(self.port), "--config", self.home + "/daemon.toml")
        for _ in range(400):
            try:
                self.session = None; self.session = self.post("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "f", "version": "0"}})[0]
                return self.post("notifications/initialized", None)
            except OSError: time.sleep(0.05)
        raise SystemExit("serve не отвечает")

    def down(self, hard=False):
        global slowest
        for p in (self.server, self.daemon):
            began = time.time(); (p.kill if hard else p.terminate)(); p.wait()
            if not hard: slowest = max(slowest, time.time() - began)

    def ready(self):
        for _ in range(1200):
            r = subprocess.run([PROGRAM, "daemon", "status", "--json"], env=self.env, capture_output=True, text=True)
            try:
                paths = json.loads(r.stdout)["paths"]
                if paths and all(p["status"] == "ready" for p in paths): return
            except ValueError: pass
            time.sleep(0.05)
        raise SystemExit("демон не готов: " + r.stdout + r.stderr)

    def post(self, method, params):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=120); h = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
        if self.session: h["Mcp-Session-Id"] = self.session
        body = {"jsonrpc": "2.0", "method": method} | ({"id": 1, "params": params} if params is not None else {})
        c.request("POST", "/mcp", json.dumps(body), h); r = c.getresponse(); t = r.read().decode(); s = r.getheader("mcp-session-id"); c.close()
        if t and not t.startswith("{"): t = [x[5:].strip() for x in t.splitlines() if x.startswith("data:") and x[5:].strip()][-1]
        return s, t

    def call(self, tool, args):
        r = json.loads(self.post("tools/call", {"name": tool, "arguments": args})[1].replace(self.root, "$ROOT"))
        try: return json.loads(r["result"]["content"][0]["text"])
        except (KeyError, ValueError): return r

    def table(self, alias, name):
        rows = []
        while True:
            r = self.call("bsl_sql", {"repo": alias, "sql": f"SELECT * FROM {name}", "limit": 500, "offset": len(rows)}).get("result", {})
            part = r.get("rows"); rows += part or []
            if part is None: return r
            if len(part) < 500: return {"columns": r["columns"], "rows": rows}


# Время индексации, размеры базы и сжатых текстов: они и должны быть разными.
SKIP = {"indexed_at", "resolved_at", "updated_at", "_meta", "uptime_sec", "started_at", "pid", "elapsed_ms", "last_ready_at", "db_size_bytes", "sqlite_mb", "indexed_mtime"}
LOOSE = {"id", "function_id", "class_id", "file_id", "object_id", "compressed_bytes", "content_bytes_compressed", "last_scan_ms", "content_blob"}


def clean(v):
    if isinstance(v, dict):
        if "columns" in v and "rows" in v:
            keep = [i for i, c in enumerate(v["columns"]) if c not in SKIP and (STRICT or c not in LOOSE)]
            v = {"rows": [[r[i] for i in keep] for r in v["rows"]]}
        return {k: clean(x) for k, x in v.items() if k not in SKIP and (STRICT or k not in LOOSE)}
    if isinstance(v, list):
        v = [clean(x) for x in v]
        return v if STRICT or not v or isinstance(v[0], (int, float)) else sorted(v, key=lambda x: json.dumps(x, sort_keys=True, ensure_ascii=False))
    return round(v, 9) if isinstance(v, float) else v


def where(a, b, p=""):
    if type(a) != type(b): return [(p, a, b)]
    if isinstance(a, dict): return [x for k in {**a, **b} for x in (where(a[k], b[k], p + "/" + k) if k in a and k in b else [(p + "/" + k, a.get(k, "—"), b.get(k, "—"))])]
    if isinstance(a, list) and len(a) != len(b):
        x, y = [json.dumps(i, ensure_ascii=False) for i in a], [json.dumps(i, ensure_ascii=False) for i in b]
        return [(f"{p}: {len(a)} и {len(b)}", [i for i in x if i not in y][:3], [i for i in y if i not in x][:3])]
    if isinstance(a, list): return [x for i, (c, d) in enumerate(zip(a, b)) for x in where(c, d, f"{p}/{i}")]
    return [] if a == b else [(p, a, b)]


live = Side(W + "/live")
for alias, _, folder in REPOS:
    place = f"{live.root}/{alias}"; shutil.copytree(folder, place, symlinks=True, ignore=shutil.ignore_patterns(".code-index", ".git", "target"))
    open(place + "/.gitignore", "a").write("\n.code-index\n")
    for words in (["init", "-q", "-b", "main"], ["add", "-A"], ["commit", "-qm", "start"]): subprocess.run([*GIT, *words], cwd=place, env=DATE, check=True)
CODE = {"rust": ".rs", "python": ".py", "bsl": ".bsl"}; serial = 0


def files(alias, folders=False):
    out = []
    for r, d, f in os.walk(f"{live.root}/{alias}"):
        d[:] = sorted(x for x in d if x not in (".git", ".code-index")); out += [os.path.join(r, x) for x in sorted(d if folders else f)]
    return out


def body(path):
    n = f"Проба{serial}"
    if path.endswith(".rs"): return f"/// Про {n}\npub fn {n}(a: u32) -> u32 {{ helper_{serial}(a); main() }}\nstruct S{n};\n"
    if path.endswith(".py"): return f'def {n}(a):\n    """Про {n}"""\n    return helper_{serial}(a)\n\nclass C{n}:\n    pass\n'
    if path.endswith(".bsl"): return f"// Про {n}\nПроцедура {n}(А) Экспорт\n\tПомощник{serial}(А);\n\tСообщить(А);\nКонецПроцедуры\n"
    return f"{n} текст {serial}\n"


def attempt():
    try: return edit()
    except OSError as e: return "не вышло", str(e), ""


def edit():
    """Одна правка. Папки и файлы берутся с диска, поэтому правка возможна всегда или пропускается."""
    global serial; serial += 1
    alias, language, _ = rnd.choice(REPOS); root = f"{live.root}/{alias}"; have = files(alias); path = rnd.choice(have) if have else root + "/a.md"
    kind = rnd.choice("add append append delete rename many git touch cut folder restore binary to_file to_folder drop_folder copy lines lines lines tokens tokens marker case empty".split())
    try:
        text = open(path, encoding="utf-8").read()
    except (UnicodeDecodeError, OSError): text = None
    write = lambda p, t: (os.makedirs(os.path.dirname(p), exist_ok=True), open(p, "w", encoding="utf-8").write(t))
    if kind == "add": path = f"{root}/new{rnd.randrange(5)}/f{serial}{CODE[language]}"; write(path, body(path))
    elif kind == "append" and text is not None: open(path, "a").write("\n" + (body(path) if path.endswith(tuple(CODE.values())) else ""))
    elif kind == "delete" and have: os.remove(path)
    elif kind == "rename" and have: os.makedirs(f"{root}/moved", exist_ok=True); os.rename(path, f"{root}/moved/{serial}_{os.path.basename(path)}")
    elif kind == "many":
        for p in rnd.sample(have, min(25, len(have))):
            if p.endswith(tuple(CODE.values())): open(p, "a").write("\n" + body(p))
    elif kind == "git": [subprocess.run([*GIT, *w], cwd=root, env=DATE, stdout=subprocess.DEVNULL) for w in (["add", "-A"], ["commit", "-qm", f"шаг {serial}"])]
    elif kind == "restore": subprocess.run([*GIT, "checkout", "-q", "-f", "HEAD", "--", "."], cwd=root)
    elif kind == "touch" and have: os.utime(path)
    elif kind == "cut" and have: os.truncate(path, rnd.randrange(os.path.getsize(path) + 1))
    elif kind == "empty" and have: open(path, "w").close()
    elif kind == "binary" and have: open(path, "wb").write(b"\0\1\2" + os.urandom(3))
    elif kind == "to_folder" and have: os.remove(path); write(f"{path}/inner{CODE[language]}", body(CODE[language]))
    elif kind in ("folder", "drop_folder", "to_file", "case"):
        folders = files(alias, True)
        if not folders: return "нечего", alias, ""
        path = rnd.choice(folders)
        if kind == "folder": os.rename(path, f"{os.path.dirname(path)}/dir{serial}")
        elif kind == "case": os.rename(path, f"{os.path.dirname(path)}/{os.path.basename(path).swapcase()}~"); os.rename(f"{os.path.dirname(path)}/{os.path.basename(path).swapcase()}~", f"{os.path.dirname(path)}/{os.path.basename(path).swapcase()}")
        else:
            shutil.rmtree(path)
            if kind == "to_file": write(path, body(path))
    elif kind == "copy" and have:
        other = rnd.choice(have); shutil.copyfile(path, other) if other != path else None
    elif kind == "lines" and text:
        lines = text.split("\n"); a, b = rnd.randrange(len(lines)), rnd.randrange(len(lines))
        if rnd.random() < 0.5: lines[a], lines[b] = lines[b], lines[a]
        else: del lines[min(a, b):min(a, b) + rnd.choice([1, 1, 3])]
        write(path, "\n".join(lines))
    elif kind == "tokens" and text:
        # Имя из этого файла меняется на имя из другого: связи между файлами рвутся и появляются.
        other = rnd.choice(have); words = lambda t: [w for w in "".join(c if c.isalnum() else " " for c in t).split() if len(w) > 3]
        try: donors = words(open(other, encoding="utf-8").read())
        except (UnicodeDecodeError, OSError): donors = []
        own = words(text)
        if own and donors: write(path, text.replace(rnd.choice(own), rnd.choice(donors), rnd.choice([1, 1, 100])))
    elif kind == "marker" and language == "bsl":
        marker, aside = f"{root}/Configuration.xml", f"{W}/{alias}-Configuration.xml"
        if os.path.isfile(marker): shutil.move(marker, aside)
        elif os.path.isfile(aside) and not os.path.exists(marker): shutil.move(aside, marker)
    return kind, alias, os.path.relpath(path, root)


def calls(alias, language, side):
    yield from [("get_stats", {"repo": alias}), ("list_files", {"repo": alias, "limit": 5000}), ("git_changed_files", {"repo": alias, "from": "HEAD"})]
    have = [os.path.relpath(p, f"{live.root}/{alias}") for p in files(alias)]
    for path in rnd.sample(have, min(12, len(have))):
        yield from [("get_file_summary", {"repo": alias, "path": path}), ("stat_file", {"repo": alias, "path": path}), ("read_file", {"repo": alias, "path": path}), ("get_imports", {"repo": alias, "file": path})]
    names = {f"Проба{rnd.randrange(serial + 1)}", "main", "Сообщить", "helper"}
    for path in rnd.sample(have, min(6, len(have))):
        got = side.call("get_file_summary", {"repo": alias, "path": path}); got = got.get("result", got); names |= {f["name"] for f in (got.get("functions") or [])[:3]}
    for name in sorted(names)[:14]:
        yield from [(t, {"repo": alias, k: name, "limit": 500}) for t, k in (("find_symbol", "name"), ("get_function", "name"), ("get_callers", "function_name"), ("get_callees", "function_name"), ("search_function", "query"), ("search_class", "query"), ("search_text", "query"))]
        yield from [("grep_code", {"repo": alias, "regex": name, "limit": 500}), ("grep_body", {"repo": alias, "pattern": name, "limit": 500}), ("grep_text", {"repo": alias, "regex": name, "limit": 500}), ("get_call_tree", {"repo": alias, "root": name})]
        if language == "bsl": yield from [("search_terms", {"repo": alias, "query": name, "limit": 500}), ("get_object_structure", {"repo": alias, "name_like": name[:4]}), ("query_call_sites", {"repo": alias, "callee": name})]


def compare(step, todo):
    global total, bad
    base = f"{W}/again"; again = Side(base); os.makedirs(again.root)
    for alias, _, _ in REPOS:
        shutil.copytree(f"{live.root}/{alias}", f"{again.root}/{alias}", symlinks=True, ignore=shutil.ignore_patterns(".code-index"))
    again.up()
    for alias, language, _ in REPOS:
        work = list(calls(alias, language, again))
        if language == "bsl":
            tables = again.call("bsl_sql", {"repo": alias, "sql": "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'fts%' AND name NOT LIKE 'sqlite%' ORDER BY name"})
            work += [("таблица", row[0]) for row in tables.get("result", {}).get("rows", []) if row[0] not in SERVICE]
        for tool, args in work:
            ask = lambda s: clean(s.table(alias, args) if tool == "таблица" else s.call(tool, args))
            want = ask(again)
            for attempt in range(8):
                d = where(ask(live), want)
                if not d: break
                time.sleep(0.4 if attempt < 5 else 2)
            total += 1
            if d:
                bad += 1; seen[tool if tool != "таблица" else args] += 1
                if seen[tool if tool != "таблица" else args] <= 3: print(f"шаг {step}", todo, tool, args, *[f"{p}\n        под демоном {str(x)[:300]}\n        заново      {str(y)[:300]}" for p, x, y in d[:3]], sep="\n    ", flush=True)
    again.down(); shutil.rmtree(base)


# Служебные таблицы оригинала: состояние самой базы, а не данные.
SERVICE = {"index_state", "repo_state", "extras_state", "phase_state", "module_variable_state", "embedding_meta"}
total = bad = slowest = 0; seen = collections.Counter(); kinds = collections.Counter(); t0 = time.time(); live.up(); compare(-1, "начало")
for step in range(STEPS):
    todo = []
    for _ in range(rnd.choice([1, 1, 2, 4, 8])):
        todo.append(attempt())
        kinds[todo[-1][0]] += 1
    if rnd.random() < 0.15:
        # Программы гибнут, пока демон применяет правку; следующая приходит, когда никто не смотрит.
        time.sleep(rnd.random() * 0.3); hard = rnd.random() < 0.7; live.down(hard); todo.append(attempt()); live.up(); todo.append(("перезапуск" + (" kill -9" if hard else ""), "", ""))
    time.sleep(1.2); live.ready(); compare(step, todo)
    if step % 10 == 9: print(f"шаг {step + 1}: сравнений {total}, расхождений {bad} {dict(seen)}, {time.time() - t0:.0f} с", flush=True)
live.down(); print("ИТОГ", STEPS, "шагов, сравнений", total, "расхождений", bad, dict(seen), dict(kinds), f"самая долгая остановка по SIGTERM {slowest * 1000:.0f} мс"); sys.exit(bad > 0)
