"""Команда `enrich`: порт и оригинал (сборка с `--features enrichment`) у одной подставной модели.

    python3 enrich.py ОРИГИНАЛ ПОРТ ПАПКА_1С РАБОЧАЯ_ПАПКА

Модель отвечает по содержимому запроса: словами, списком, пусто, ошибками 400 и 500, не-JSON. Сверяются запросы
к модели, вывод и код команды, слова в базе и ответы `search_terms`."""
import atexit, collections, hashlib, http.client, http.server, json, os, shutil, signal, socket, subprocess, sys, threading, time
signal.signal(signal.SIGTERM, lambda *a: sys.exit(1))
ORIG, PORT, SOURCE, W = [os.path.abspath(p) for p in sys.argv[1:5]]; bad = total = 0
class Model(http.server.BaseHTTPRequestHandler):
    seen = []; tries = collections.Counter(); mode = "mixed"; lock = threading.Lock(); protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def do_POST(self):
        raw = self.rfile.read(int(self.headers["Content-Length"])); body = json.loads(raw); user = body["messages"][-1]["content"]
        n = int(hashlib.sha256(user.encode()).hexdigest(), 16)
        with self.lock:
            self.tries[user] += 1; attempt = self.tries[user]
            self.seen.append((self.path, self.headers.get("Authorization"), self.headers.get("Content-Type"), json.dumps(body, ensure_ascii=False)))
        words = [["остаток", "склад", "проводка", "счёт", "Ёлка", "документ", "оплата", "курс валюты"][(n >> 8 * i) % 8] for i in range(4)]
        code, text = 200, ", ".join(words); kind = n % 23 if self.mode == "mixed" else 99
        if kind == 0: text = "\n".join(f"{i + 1}. {w}" for i, w in enumerate(words))
        elif kind == 1: text = "\r\n".join(f"- {w}  " for w in words) + "\r\n\r\n"
        elif kind == 2: text = ""
        elif kind == 3: text = " ,, \n , "
        elif kind == 4: text = "• " + words[0] + ",,  " + words[1] + " , ,\t" + words[2] + "\n2) " + words[3] + ","
        elif kind == 5 and attempt == 1: code = 500
        elif kind == 6: code = 400
        elif kind == 7 and self.mode == "mixed" and n % 5 == 0: code = 503
        elif kind == 8: text = None
        elif kind == 9: text = "* " + words[0] + "\n\u00a0\u2003" + words[1] + "\u2028" + words[2] + "\x0b" + words[3]
        elif kind == 10: text = "10.5 " + words[0] + "\n1.2. " + words[1] + "\n—" + words[2] + "\n**" + words[3] + "**"
        out = json.dumps({"id": "x", "choices": [{"index": 0, "message": {"role": "assistant", "content": text}}]}, ensure_ascii=n % 2 == 0).encode()
        if kind == 11: out = b"<html>busy</html>"
        if kind == 12: out = b'{"choices": []}'
        if code != 200: out = ("отказ " + "я" * 700).encode()
        self.send_response(code); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(out))); self.end_headers(); self.wfile.write(out)
class Server(http.server.ThreadingHTTPServer): request_queue_size = 128; daemon_threads = True
model = Server(("127.0.0.1", 0), Model); threading.Thread(target=model.serve_forever, daemon=True).start()
def free():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p
class Side:
    def __init__(self, name, program):
        self.name, self.program, self.home, self.repo = name, program, f"{W}/{name}/home", f"{W}/{name}/demo"
        shutil.rmtree(f"{W}/{name}", ignore_errors=True); os.makedirs(self.home); shutil.copytree(SOURCE, self.repo, ignore=shutil.ignore_patterns(".code-index", ".git"))
        self.env = dict(os.environ, CODE_INDEX_HOME=self.home, HOME=self.home, ENRICH_KEY="sk-проверка".encode().hex()); self.log = open(self.home + "/out.txt", "a")
        self.config(); self.serving(lambda: None)
    def config(self, name="m1", enrichment=True, key=True, extra=""):
        text = f'[daemon]\nhttp_host = "127.0.0.1"\nhttp_port = 0\n[[paths]]\npath = "{self.repo}"\nalias = "demo"\nlanguage = "bsl"\n[mcp]\ndedup_enabled = false\n'
        if enrichment: text += f'[enrichment]\nenabled = true\nurl = "http://127.0.0.1:{model.server_port}/v1/chat/completions"\nmodel = "{name}"\nbatch_size = 16\n' + ('api_key_env = "ENRICH_KEY"\n' if key else "") + extra
        open(self.home + "/daemon.toml", "w").write(text)
    def serving(self, work):
        port = free(); d = subprocess.Popen([self.program, "daemon", "run"], env=self.env, stdout=self.log, stderr=self.log); atexit.register(d.kill)
        for _ in range(3000):
            r = subprocess.run([self.program, "daemon", "status", "--json"], env=self.env, capture_output=True, text=True)
            try:
                if [p["status"] for p in json.loads(r.stdout)["paths"]] == ["ready"]: break
            except ValueError: pass
            time.sleep(0.05)
        else: raise SystemExit(self.name + ": демон не готов")
        s = subprocess.Popen([self.program, "serve", "--transport", "http", "--port", str(port), "--config", self.home + "/daemon.toml"], env=self.env, stdout=self.log, stderr=self.log); atexit.register(s.kill); self.port = port; self.session = None
        for _ in range(400):
            try: self.session = self.post({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "f", "version": "0"}}})[0]; break
            except OSError: time.sleep(0.05)
        self.post({"jsonrpc": "2.0", "method": "notifications/initialized"}); out = work()
        for p in (s, d): p.terminate(); p.wait()
        return out
    def post(self, body):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60); h = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
        if self.session: h["Mcp-Session-Id"] = self.session
        c.request("POST", "/mcp", json.dumps(body), h); r = c.getresponse(); t = r.read().decode(); s = r.getheader("mcp-session-id"); c.close()
        if t and not t.startswith("{"): t = [x[5:].strip() for x in t.splitlines() if x.startswith("data:") and x[5:].strip()][-1]
        return s, t
    def call(self, tool, **args):
        for _ in range(600):
            out = self.once(tool, args)
            if out.get("status") != "indexing": return out
            time.sleep(0.1)
        raise SystemExit(self.name + ": слой 1С не готов")
    def once(self, tool, args):
        r = json.loads(self.post({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": tool, "arguments": {"repo": "demo", **args}}})[1]).get("result", {})
        try: return json.loads(r["content"][0]["text"])
        except (KeyError, ValueError): return r
    def enrich(self, *args):
        Model.seen.clear(); Model.tries.clear(); r = subprocess.run([self.program, "enrich", "--path", self.repo, *args], env=self.env, capture_output=True, text=True, timeout=900)
        sent = sorted(Model.seen); keys = os.environ.get("SHOW") and r.stderr
        if keys: print(self.name, keys[-1500:])
        return {"code": r.returncode, "out": r.stdout, "sent": sent, "leak": self.env.get("ENRICH_KEY", "нет ключа") in r.stdout + r.stderr}
    def look(self):
        def work():
            rows = [self.call("bsl_sql", sql=f"SELECT proc_key, terms, signature FROM procedure_enrichment ORDER BY proc_key LIMIT 40 OFFSET {n}") for n in range(0, 1000, 40)]
            sums = self.call("bsl_sql", sql="SELECT signature, count(*) n, sum(length(terms)) l FROM procedure_enrichment GROUP BY signature ORDER BY signature")
            found = {q: ranked(self.call("search_terms", query=q, limit=500)) for q in ("остаток", "склад проводка", "елка", "Ёлка", "курс валюты", "документ", "оплата счёт", "10.5", "запись")}
            return {"rows": rows, "sums": sums, "found": found}
        return self.serving(work)
def ranked(answer):
    """Равные по оценке идут у порта по пути, у оригинала по записи в базу: хвост равных, обрезанный пределом, не сверяется."""
    rows = answer["result"]["results"]; scores = [round(x["score"], 9) for x in rows]; answer["result"]["results"] = [x for x, s in zip(rows, scores) if s != scores[-1]] if len(rows) >= 100 else rows
    return [answer, sorted(map(str, scores))]
def clean(v):
    if isinstance(v, dict): return {k: clean(x) for k, x in v.items() if k not in ("score", "_meta", "elapsed_ms", "updated_at", "id", "function_id")}
    if isinstance(v, list): v = [clean(x) for x in v]; return sorted(v, key=lambda x: json.dumps(x, sort_keys=True, ensure_ascii=False)) if v and isinstance(v[0], (dict, list, str)) else v
    return v
def check(what, a, b):
    global bad, total
    for k in a:
        total += 1
        if clean(a[k]) == clean(b.get(k)): continue
        bad += 1; x, y = json.dumps(clean(a[k]), ensure_ascii=False), json.dumps(clean(b.get(k)), ensure_ascii=False); i = next((i for i, (c, d) in enumerate(zip(x, y)) if c != d), min(len(x), len(y)))
        print(f"{what}, {k}: отличие с {i}-го знака\n  оригинал …{x[max(0, i - 80):i + 160]}\n  порт     …{y[max(0, i - 80):i + 160]}", flush=True)
sides = [Side("orig", ORIG), Side("port", PORT)]
def step(what, args=(), look=True, before=lambda s: None):
    [before(s) for s in sides]; a, b = [s.enrich(*args) for s in sides]; check(what, a, b); print(f"— {what}: код {a['code']}/{b['code']}, запросов {len(a['sent'])}/{len(b['sent'])}, {a['out'].strip()}", flush=True)
    if look: x, y = [s.look() for s in sides]; check(what + " → база", x, y); print("   ", json.dumps(x["sums"], ensure_ascii=False)[:300], flush=True)
def edit(s):
    path = sorted(os.path.join(r, f) for r, d, fs in os.walk(s.repo) for f in fs if f.endswith(".bsl"))
    open(path[0], "a").write("\n// Новая\nПроцедура НоваяПроцедура() Экспорт\nКонецПроцедуры\n"); os.remove(path[1]); s.serving(lambda: None)
again, send = ("--reenrich",), ("--confirm",)
step("без ключей: только число процедур"); step("--limit 5 без --confirm", ("--limit", "5"), look=False); step("--confirm, модель с ошибками", send); step("--confirm: повтор только неудавшихся", send)
step("--reenrich: все заново", again); step("после правки файлов", send, before=edit); Model.mode = "good"; step("модель исправилась", again); step("другая модель без --reenrich", send, before=lambda s: s.config("m2"))
step("другая модель", again); step("без ключа, свой промпт", again, before=lambda s: s.config("m2", key=False, extra='prompt_template = "Дай «слова»\\n\\t\\"через\\" запятую"\n'))
# С --limit порт берёт первые по пути, а оригинал — по порядку записи в базу: сверяется только их число.
a, b = [s.enrich("--limit", "7", *again) for s in sides]; check("--limit 7", {**a, "sent": len(a["sent"])}, {**b, "sent": len(b["sent"])})
step("ключа нет в окружении", again, look=False, before=lambda s: (s.config("m2"), s.env.pop("ENRICH_KEY"))); step("нет секции", look=False, before=lambda s: s.config(enrichment=False))
print("ИТОГ: сверок", total, "расхождений", bad); sys.exit(bad > 0)
