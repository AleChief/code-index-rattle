"""Федерация на трёх машинах: порт и оригинал во всех сочетаниях, в том числе без одного узла.

    python3 three_machines.py ПАПКА ОРИГИНАЛ ПОРТ ВЫЗОВОВ ЗЕРНО

Узлы — 127.0.0.1, .2 и .3, у каждого один репозиторий: в ПАПКЕ лежат `code` (Rust), `demo` (1С) и `pyth` (Python).
Случайные вызовы сравниваются с тремя оригиналами. Порядок файлов зависит от диска, тексты сетевых ошибок — от
библиотек: такие расхождения ожидаемы."""
import signal, http.client, json, os, random, re, shutil, socket, subprocess, sys, time, atexit
W, ORIG, PORT = [os.path.abspath(x) for x in sys.argv[1:4]]; COUNT, SEED = int(sys.argv[4]), int(sys.argv[5])
REPOS = {"code": (W + "/code", "rust", 0), "demo": (W + "/demo", "bsl", 1), "pyth": (W + "/pyth", "python", 2)}
IPS = ["127.0.0.1", "127.0.0.2", "127.0.0.3"]
def port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p
class World:
    def __init__(self, name, programs):
        self.ports = [port() for _ in IPS]; self.procs = []; self.homes = []
        for n, program in enumerate(programs):
            home = f"{W}/home-{name}-{n}"; shutil.rmtree(home, ignore_errors=True); os.makedirs(home); self.homes.append(home)
            own = "".join(f'[[paths]]\npath = "{p}"\nalias = "{a}"\nlanguage = "{l}"\n' for a, (p, l, m) in REPOS.items() if m == n)
            open(home + "/daemon.toml", "w").write('[daemon]\nhttp_host = "127.0.0.1"\nhttp_port = 0\n[mcp]\ndedup_enabled = false\n' + own)
            rows = "".join(f'[[paths]]\nalias = "{a}"\nip = "{IPS[m]}"\nport = {self.ports[m]}\n' for a, (p, l, m) in REPOS.items())
            open(home + "/serve.toml", "w").write(f'[me]\nip = "{IPS[n]}"\n{rows}')
            env = dict(os.environ, CODE_INDEX_HOME=home, HOME=home); log = open(home + "/out.txt", "w")
            d = subprocess.Popen([program, "daemon", "run"], env=env, stdout=log, stderr=log); atexit.register(d.terminate)
            for _ in range(600):
                r = subprocess.run([program, "daemon", "status", "--json"], env=env, capture_output=True, text=True)
                try:
                    if all(x["status"] == "ready" for x in json.loads(r.stdout)["paths"]) and json.loads(r.stdout)["paths"]: break
                except ValueError: pass
                time.sleep(0.1)
            p = subprocess.Popen([program, "serve", "--transport", "http", "--port", str(self.ports[n]), "--config", home + "/daemon.toml", "--serve-config", home + "/serve.toml"], env=env, stdout=log, stderr=log)
            atexit.register(p.terminate); self.procs.append((d, p))
        self.sessions = [self.open(n) for n in range(3)]
    def post(self, n, body, session=None):
        c = http.client.HTTPConnection(IPS[n], self.ports[n], timeout=60)
        h = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
        if session: h["Mcp-Session-Id"] = session
        c.request("POST", "/mcp", json.dumps(body), h); r = c.getresponse(); t = r.read().decode(); s = r.getheader("mcp-session-id"); c.close()
        if t.startswith(("event", "data", "id", ":", "retry")):
            t = [x[5:].strip() for x in t.splitlines() if x.startswith("data:") and x[5:].strip()][-1]
        return s, t
    def open(self, n):
        for _ in range(200):
            try:
                s, _ = self.post(n, {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "f", "version": "0"}}})
                self.post(n, {"jsonrpc": "2.0", "method": "notifications/initialized"}, s); return s
            except OSError: time.sleep(0.05)
        raise SystemExit("serve не отвечает")
    def call(self, n, tool, args):
        t = self.post(n, {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": args}}, self.sessions[n])[1]
        for p in self.ports: t = t.replace(str(p), "$PORT")
        return json.loads(t)
    def kill(self, n):
        for x in self.procs[n]: x.terminate(); x.wait()
def clean(v):
    if isinstance(v, dict):
        if "text" in v and isinstance(v["text"], str):
            try: v = {**v, "text": json.loads(v["text"])}
            except ValueError: pass
        return {k: clean(x) for k, x in v.items() if k not in ("indexed_at", "mtime", "compressed_bytes", "uptime_sec", "_meta", "id", "function_id", "class_id", "file_id", "db_size_bytes", "started_at", "pid", "version", "elapsed_ms", "last_scan_ms", "content_bytes_compressed")}
    if isinstance(v, list): return [clean(x) for x in v]
    return re.sub(r"\d+ ?(ms|мс)", "N", re.sub(r"(упал: |недоступ\w+: ?|error sending request).*", r"\1…", v)) if isinstance(v, str) else v
signal.signal(signal.SIGTERM, lambda *a: sys.exit(1))
rnd = random.Random(SEED)
words = ["repo", "path", "index", "Склад", "Товар", "compare", "main", "parse", "Сохранить", "ПриОткрытии", "open", "read", "write", "цена", "new", "from", "json", "run"]
pat = ["def \\w+\\(self", "fn \\w+_test", "TODO", "Процедура При", "import json", "unwrap\\(\\)", "Возврат", "\\bconst\\b", "[А-Я]{4,}", "(", "assert"]
sets = [{"repo": "*"}, {"repos": ["code", "demo"]}, {"repos": ["demo", "pyth", "code"]}, {"repo": "code"}, {"repo": "demo"}, {"repo": "pyth"}, {"repo": "*o*"}, {"repos": ["pyth", "нет"]}, {"repo": "нет"}, {}]
def make():
    q = rnd.choice(words); w = dict(rnd.choice(sets)); lim = {"limit": rnd.choice([1, 3, 10, 40])} if rnd.random() < 0.7 else {}
    big = {"max_response_bytes": rnd.choice([2000, 9000, 60000])} if rnd.random() < 0.3 else {}
    return rnd.choice([
        ("grep_code", {**w, "regex": rnd.choice(pat), **lim, **big}), ("grep_code", {**w, "pattern": q, **lim, **big}), ("grep_text", {**w, "regex": rnd.choice(pat), **lim, **big}),
        ("grep_body", {**w, "pattern": q, **lim}), ("find_symbol", {**w, "name": q, **lim, **big}), ("find_symbol", {**w, "name": rnd.choice(["main", "run", "new", "walk", "ПриОткрытии", "ОбработкаПроведения"]), **lim}),
        ("search_function", {**w, "query": q, **lim}), ("search_class", {**w, "query": q, **lim}), ("search_text", {**w, "query": q, **lim}), ("list_files", {**w, "pattern": rnd.choice(["**/*.rs", "*.py", "**/*.xml", "**/Forms/**", "docs/*"]), **lim, **big}),
        ("get_function", {**w, "name": rnd.choice(["main", "run", "walk", "ОбработкаПроведения", "нет"])}), ("get_callers", {**w, "function_name": rnd.choice(["main", "unwrap", "Сообщить", "clean"]), **lim}),
        ("get_callees", {**w, "function_name": rnd.choice(["main", "run", "ОбработкаПроведения"])}), ("get_object_structure", {**w, "full_name": rnd.choice(["Catalog.Товары", "Document.РасходТовара", "Catalog.Нет"]), **big}),
        ("get_object_structure", {**w, "name_like": rnd.choice(["Товар", "Склад", "а"]), **lim}), ("read_file", {**w, "path": rnd.choice(["compare.py", "crates/code-index/src/main.rs", "нет"])}),
        ("stat_file", {**w, "path": rnd.choice(["compare.py", "crates/code-index/src/main.rs"])}), ("get_stats", dict(w)), ("get_file_summary", {**w, "path": rnd.choice(["compare.py", "crates/code-index/src/main.rs"])}), ("get_imports", {**w, "module": q}),
        ("search_terms", {**w, "query": q, **lim}), ("bsl_sql", {**w, "sql": "SELECT meta_type, count(*) n FROM metadata_objects GROUP BY 1 ORDER BY 1"}), ("get_role_rights", {**w, "object": "Catalog.Товары"}), ("find_path", {**w, "from": "main", "to": "run"})])
calls = [(rnd.randrange(3), *make()) for _ in range(COUNT)]
base = World("ooo", [ORIG] * 3); base2 = [base.call(*c) for c in calls]; again = [base.call(*c) for c in calls]
unstable = sum(clean(a) != clean(b) for a, b in zip(base2, again)); base.kill(1); down = [base.call(*c) for c in calls[:80] if c[0] != 1]
base.kill(0); base.kill(2)
names = {"ppp": [PORT] * 3, "poo": [PORT, ORIG, ORIG], "opp": [ORIG, PORT, PORT], "pop": [PORT, ORIG, PORT]}
from collections import Counter
def where(a, b, p=""):
    if type(a) != type(b): return [(p, a, b)]
    if isinstance(a, dict): return [x for k in {**a, **b} for x in (where(a[k], b[k], p + "/" + k) if k in a and k in b else [(p + "/" + k, a.get(k, "—"), b.get(k, "—"))])]
    if isinstance(a, list): return [(p, len(a), len(b))] if len(a) != len(b) else [x for i, (c, d) in enumerate(zip(a, b)) for x in where(c, d, f"{p}/{i}")]
    return [] if a == b else [(p, a, b)]
print("оригинал сам с собой:", unstable, "из", COUNT, flush=True)
for name, programs in names.items():
    w = World(name, programs); bad = Counter(); shown = Counter()
    for c, want in zip(calls, base2):
        got = w.call(*c); d = where(clean(want), clean(got))
        if d:
            bad[c[1]] += 1; shown[c[1]] += 1
            if shown[c[1]] <= 2: print(name, c, *[(p, str(x)[:160], str(y)[:160]) for p, x, y in d[:2]], sep="\n     ", flush=True)
    w.kill(1); lost = 0
    for c, want in zip([c for c in calls[:80] if c[0] != 1], down):
        got = w.call(*c); d = where(clean(want), clean(got))
        if d:
            lost += 1
            if lost <= 3: print(name, "без B", c, *[(p, str(x)[:200], str(y)[:200]) for p, x, y in d[:2]], sep="\n     ", flush=True)
    print(name, "вызовов", COUNT, "расхождений", sum(bad.values()), dict(bad), "| без узла B:", len(down), "расхождений", lost, flush=True)
    w.kill(0); w.kill(2)
