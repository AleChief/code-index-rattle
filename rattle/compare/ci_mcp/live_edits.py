"""Живые правки: порт и оригинал следят за одинаковыми папками, пока файлы в них меняются.

    python3 live_edits.py ОРИГИНАЛ ПОРТ ИМЯ:ЯЗЫК:ПАПКА,... ШАГОВ ЗЕРНО [РАБОЧАЯ_ПАПКА]

Папки копируются. Правки: новые, удалённые, переименованные, обрезанные и нетронутые файлы, переезд папки,
25 файлов сразу, коммит, возврат к коммиту, остановка и kill -9 обоих процессов. После каждого шага ответы
сравниваются. Порядок равных строк не сравнивается, его проверяет `tools.py`. Корневой Configuration.xml не
трогается: без него оригинал отвечает по прежним данным. Рёбра файлов Python в базе 1С не
считаются: после правки оригинал их не обновляет."""
import atexit, collections, http.client, json, os, random, shutil, signal, socket, subprocess, sys, tempfile, time
sys.dont_write_bytecode = True
signal.signal(signal.SIGTERM, lambda *a: sys.exit(1))
ORIG, PORT = [os.path.abspath(p) for p in sys.argv[1:3]]; REPOS = [r.split(":") for r in sys.argv[3].split(",")]; STEPS, SEED = int(sys.argv[4]), int(sys.argv[5])
W = tempfile.mkdtemp(prefix=f"live-{SEED}-", dir=sys.argv[6] if len(sys.argv) > 6 else None)
G = ["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]
def free():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p
class Side:
    def __init__(self, name, program):
        self.name, self.program, self.home, self.root = name, program, f"{W}/{name}/home", f"{W}/{name}/repos"
        os.makedirs(self.home); os.makedirs(self.root); self.port = free()
        text = '[daemon]\nhttp_host = "127.0.0.1"\nhttp_port = 0\n[mcp]\ndedup_enabled = false\n'
        for a, l, p in REPOS:
            shutil.copytree(p, f"{self.root}/{a}", symlinks=True, ignore=shutil.ignore_patterns(".code-index", "target"))
            if not os.path.isdir(f"{self.root}/{a}/.git"):
                subprocess.run(["git", "init", "-q", "-b", "main"], cwd=f"{self.root}/{a}")
                open(f"{self.root}/{a}/.gitignore", "a").write("\n.code-index\n")
                subprocess.run([*G, "add", "-A"], cwd=f"{self.root}/{a}"); subprocess.run([*G, "commit", "-qm", "start"], cwd=f"{self.root}/{a}")
            text += f'[[paths]]\npath = "{self.root}/{a}"\nalias = "{a}"\nlanguage = "{l}"\n'
        open(self.home + "/daemon.toml", "w").write(text)
        self.env = dict(os.environ, CODE_INDEX_HOME=self.home, HOME=self.home); self.log = open(self.home + "/out.txt", "a"); self.up()
    def up(self):
        self.d = subprocess.Popen([self.program, "daemon", "run"], env=self.env, stdout=self.log, stderr=self.log); atexit.register(self.d.kill); self.ready()
        self.s = subprocess.Popen([self.program, "serve", "--transport", "http", "--port", str(self.port), "--config", self.home + "/daemon.toml"], env=self.env, stdout=self.log, stderr=self.log); atexit.register(self.s.kill); self.open()
    def down(self, hard):
        for p in (self.s, self.d): (p.kill if hard else p.terminate)(); p.wait()
    def ready(self):
        for _ in range(3000):
            r = subprocess.run([self.program, "daemon", "status", "--json"], env=self.env, capture_output=True, text=True)
            try:
                if all(p["status"] == "ready" for p in json.loads(r.stdout)["paths"]) and json.loads(r.stdout)["paths"]: return
            except ValueError: pass
            time.sleep(0.05)
        raise SystemExit(self.name + ": демон не готов")
    def post(self, body, session=None):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60); h = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
        if session: h["Mcp-Session-Id"] = session
        c.request("POST", "/mcp", json.dumps(body), h); r = c.getresponse(); t = r.read().decode(); s = r.getheader("mcp-session-id"); c.close()
        if not t.startswith("{") and t: t = [x[5:].strip() for x in t.splitlines() if x.startswith("data:") and x[5:].strip()][-1]
        return s, t
    def open(self):
        for _ in range(400):
            try:
                self.session, _ = self.post({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "f", "version": "0"}}})
                return self.post({"jsonrpc": "2.0", "method": "notifications/initialized"}, self.session)
            except OSError: time.sleep(0.05)
        raise SystemExit("serve не отвечает")
    def call(self, tool, args):
        t = self.post({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": args}}, self.session)[1].replace(self.root, "$ROOT")
        return json.loads(t)
SKIP = {"indexed_at", "mtime", "compressed_bytes", "uptime_sec", "_meta", "id", "function_id", "class_id", "file_id", "db_size_bytes", "started_at", "pid", "elapsed_ms", "last_scan_ms", "content_bytes_compressed", "header_usage", "last_ready_at", "indexed_mtime", "file_annotations", "file_annotations_incomplete", "ambiguous_name"}
def clean(v):
    if isinstance(v, dict):
        if isinstance(v.get("text"), str) and v.get("type") == "text":
            try: v = {**v, "text": json.loads(v["text"])}
            except ValueError: pass
        return {k: round(x, 9) if k == "score" else clean(x) for k, x in v.items() if k not in SKIP}
    if isinstance(v, list):
        v = [clean(x) for x in v]
        return sorted(v, key=lambda x: json.dumps(x, sort_keys=True, ensure_ascii=False)) if v and isinstance(v[0], (dict, str)) else v   # порядок равных сверяют другие проверки
    return v
def where(a, b, p=""):
    if type(a) != type(b): return [(p, a, b)]
    if isinstance(a, dict): return [x for k in {**a, **b} for x in (where(a[k], b[k], p + "/" + k) if k in a and k in b else [(p + "/" + k, a.get(k, "—"), b.get(k, "—"))])]
    if isinstance(a, list): return [(p, len(a), len(b))] if len(a) != len(b) else [x for i, (c, d) in enumerate(zip(a, b)) for x in where(c, d, f"{p}/{i}")]
    return [] if a == b else [(p, a, b)]
rnd = random.Random(SEED); sides = [Side("orig", ORIG), Side("port", PORT)]; A = sides[0]
EXT = (".rs", ".py", ".bsl", ".xml", ".md", ".js", ".toml", ".json")
def files(alias):
    out = []
    for r, d, f in os.walk(f"{A.root}/{alias}"):
        d[:] = sorted(x for x in d if x not in (".git", ".code-index")); out += [os.path.relpath(os.path.join(r, x), f"{A.root}/{alias}") for x in sorted(f) if x.endswith(EXT) and x != "Configuration.xml"]
    return out
serial = 0
def body(path):
    global serial; serial += 1; n = f"Проба{serial}"
    if path.endswith(".rs"): return n, f"/// Про {n}\npub fn {n}(a: u32) -> u32 {{ helper_{serial}(a); main() }}\nstruct S{n};\n"
    if path.endswith(".py"): return n, f'def {n}(a):\n    """Про {n}"""\n    return helper_{serial}(a)\n\nclass C{n}:\n    pass\n'
    if path.endswith(".bsl"): return n, f"// Про {n}\nПроцедура {n}(А) Экспорт\n\tПомощник{serial}(А);\n\tСообщить(А);\nКонецПроцедуры\n"
    return n, f"{n} текст {serial}\n"
def both(f):
    for s in sides: f(s.root)
def edit():
    global serial; serial += 1
    alias, lang, _ = rnd.choice(REPOS); have = files(alias); kind = rnd.choice(["add", "add", "append", "append", "delete", "rename", "many", "git", "touch", "cut", "folder", "restore", "same"])
    name = None; path = rnd.choice(have) if have else None
    def write(p, t, mode="w"):
        def f(root):
            os.makedirs(os.path.dirname(f"{root}/{alias}/{p}") or ".", exist_ok=True); open(f"{root}/{alias}/{p}", mode).write(t)
        both(f)
    if kind == "add" or path is None: path = f"new{rnd.randrange(5)}/f{serial}" + {"rust": ".rs", "python": ".py", "bsl": ".bsl"}[lang]; name, t = body(path); write(path, t)
    elif kind == "append": name, t = body(path) if not path.endswith((".xml", ".json", ".toml")) else (None, "\n"); write(path, "\n" + t, "a")
    elif kind == "delete": both(lambda r: os.remove(f"{r}/{alias}/{path}"))
    elif kind == "rename": both(lambda r: (os.makedirs(f"{r}/{alias}/moved", exist_ok=True), os.rename(f"{r}/{alias}/{path}", f"{r}/{alias}/moved/{serial}_{os.path.basename(path)}")))
    elif kind == "many":
        for p in rnd.sample(have, min(25, len(have))):
            if p.endswith((".rs", ".py", ".bsl")): name, t = body(p); write(p, "\n" + t, "a")
    elif kind == "git": both(lambda r: (subprocess.run([*G, "add", "-A"], cwd=f"{r}/{alias}"), subprocess.run([*G, "commit", "-qm", f"шаг {serial}"], cwd=f"{r}/{alias}", stdout=subprocess.DEVNULL, env=dict(os.environ, GIT_AUTHOR_DATE="2026-01-01T00:00:00Z", GIT_COMMITTER_DATE="2026-01-01T00:00:00Z"))))
    elif kind == "touch": both(lambda r: os.utime(f"{r}/{alias}/{path}"))
    elif kind == "cut" and path.endswith((".rs", ".py", ".bsl", ".js")): both(lambda r: open(f"{r}/{alias}/{path}", "w").close())   # оборванный код оригинал разбирает по-своему
    elif kind == "cut": n = rnd.randrange(2000); both(lambda r: os.truncate(f"{r}/{alias}/{path}", min(n, os.path.getsize(f"{r}/{alias}/{path}"))))
    elif kind == "folder": d = os.path.dirname(path); d and d.count("/") >= 1 and both(lambda r: os.rename(f"{r}/{alias}/{d}", f"{r}/{alias}/dir{serial}"))
    elif kind == "restore": both(lambda r: subprocess.run([*G, "checkout", "-q", "-f", "HEAD", "--", "."], cwd=f"{r}/{alias}"))
    elif kind == "same": t = open(f"{A.root}/{alias}/{path}", "rb").read(); both(lambda r: open(f"{r}/{alias}/{path}", "wb").write(t))
    return kind, alias, path, name
def calls(alias, path, name):
    lang = next(l for a, l, _ in REPOS if a == alias); name = name or "main"; some = rnd.choice(files(alias) or ["x"])
    yield from [("get_stats", {"repo": alias}), ("find_symbol", {"repo": alias, "name": name}), ("get_function", {"repo": alias, "name": name}), ("search_function", {"repo": alias, "query": name, "limit": 500}),
        ("search_text", {"repo": alias, "query": "текст", "limit": 200}), ("grep_code", {"repo": alias, "regex": "Проба\\d+", "limit": 500}), ("grep_body", {"repo": alias, "pattern": "омощник", "limit": 500}),
        ("get_callers", {"repo": alias, "function_name": "Сообщить" if lang == "bsl" else "main", "limit": 500}), ("get_callees", {"repo": alias, "function_name": name if name != "main" else "нет"}), ("list_files", {"repo": alias, "pattern": "**/*", "limit": 500}),
        ("stat_file", {"repo": alias, "path": path or some}), ("read_file", {"repo": alias, "path": some}), ("get_file_summary", {"repo": alias, "path": some}), ("grep_text", {"repo": alias, "regex": "текст|TODO", "limit": 500}), ("get_imports", {"repo": alias, "file": some})]
    if lang == "bsl":
        yield from [("bsl_sql", {"repo": alias, "sql": q}) for q in ("SELECT meta_type, count(*) n FROM metadata_objects GROUP BY 1 ORDER BY 1", "SELECT count(*) n FROM proc_call_graph WHERE caller_proc_key NOT LIKE '%.py::%'", "SELECT count(*) f, sum(lines_total) l FROM files", "SELECT count(*) FROM metadata_code_usages", "SELECT count(*) FROM functions")]
        yield from [("get_object_structure", {"repo": alias, "name_like": "а", "limit": 50}), ("search_terms", {"repo": alias, "query": name, "limit": 500}), ("find_references", {"repo": alias, "object": "Catalog.Товары"})]
total = bad = 0; seen = collections.Counter(); t0 = time.time()
for step in range(STEPS):
    todo = [edit() for _ in range(rnd.choice([1, 1, 1, 2, 4]))]
    if rnd.random() < 0.08:
        hard = rnd.random() < 0.5; [s.down(hard) for s in sides]; todo.append(edit()); [s.up() for s in sides]; todo.append(("ПЕРЕЗАПУСК" + (" kill -9" if hard else ""), "", "", ""))
    time.sleep(2.2); [s.ready() for s in sides]; time.sleep(0.3)
    for kind, alias, path, name in todo:
        if not alias: continue
        for tool, args in calls(alias, path, name):
            for attempt in range(12):
                a, b = [clean(s.call(tool, args)) for s in sides]; d = where(a, b)
                if not d: break
                time.sleep(0.5 if attempt < 6 else 1.5)
            total += 1
            if d:
                bad += 1; seen[tool] += 1
                if seen[tool] <= 3: print(f"шаг {step}", todo, tool, args, *[(p, str(x)[:200], str(y)[:200]) for p, x, y in d[:3]], sep="\n    ", flush=True)
    if step % 10 == 9: print(f"шаг {step + 1}: сравнений {total}, расхождений {bad} {dict(seen)}, {time.time() - t0:.0f} с", flush=True)
print("ИТОГ", STEPS, "шагов, сравнений", total, "расхождений", bad, dict(seen)); [s.down(False) for s in sides]; shutil.rmtree(W, ignore_errors=True); sys.exit(bad > 0)
