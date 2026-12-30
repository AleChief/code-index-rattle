"""Нагрузка под непрерывными правками: ответы должны быть цельными, не идти назад и догнать диск в конце.

    python3 stress.py ПРОГРАММА СЕКУНД КЛИЕНТОВ

Каждый файл — функция из 30 строк с номером версии. Смесь версий, старая версия после новой, ошибка и обрыв связи
считаются ошибками. По ходу печатаются память, открытые файлы и потоки serve и демона."""
import http.client, json, os, random, re, shutil, socket, subprocess, sys, tempfile, threading, time
prog, seconds, clients = os.path.abspath(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3]); N = 400
W = tempfile.mkdtemp(prefix="stress"); R = W + "/r"; os.makedirs(R + "/a"); os.makedirs(R + "/b")
s = socket.socket(); s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]; s.close()
version = [0] * N; lock = threading.Lock()
def text(i, v): return f'"""файл{i} версия{v}"""\n\n\ndef fn_{i}():\n    """док{i} v{v}"""\n' + "".join(f'    step_{i}("m{i}_{v}_{k}")\n' for k in range(30)) + "\n\ndef пара_%d():\n    fn_%d()\n" % (i, i)
def put(i, v):
    p = f"{R}/a/f{i}.py"; open(p + ".tmp", "w").write(text(i, v)); os.rename(p + ".tmp", p)
for i in range(N): put(i, 0)
open(W + "/daemon.toml", "w").write(f'[daemon]\nhttp_port = 0\n[mcp]\ndedup_enabled = false\n[[paths]]\npath = "{R}"\nalias = "r"\nlanguage = "python"\n')
env = dict(os.environ, HOME=W, CODE_INDEX_HOME=W); log = open(W + "/log", "w")
d = subprocess.Popen([prog, "daemon", "run"], env=env, stdout=log, stderr=log)
while '"ready"' not in subprocess.run([prog, "daemon", "status", "--json"], env=env, capture_output=True, text=True).stdout: time.sleep(0.1)
sv = subprocess.Popen([prog, "serve", "--transport", "http", "--port", str(port), "--config", W + "/daemon.toml"], env=env, stdout=log, stderr=log)
stop = time.time() + seconds; bad, count, slow = [], [0] * clients, [0.0] * clients
def rpc(c, body, sid=None):
    h = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
    if sid: h["Mcp-Session-Id"] = sid
    c.request("POST", "/mcp", json.dumps(body), h); r = c.getresponse(); t = r.read().decode(); 
    for l in t.splitlines():
        if l.startswith("data:") and len(l) > 6: t = l[5:]
    return r.status, t, r.getheader("mcp-session-id")
def client(n):
    rnd = random.Random(n); seen = {}
    for _ in range(200):
        try: c = http.client.HTTPConnection("127.0.0.1", port, timeout=60); st, t, sid = rpc(c, {"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}); break
        except OSError: time.sleep(0.05)
    rpc(c, {"jsonrpc": "2.0", "method": "notifications/initialized"}, sid)
    while time.time() < stop:
        i = rnd.randrange(N); tool, args = rnd.choice([("get_function", {"name": f"fn_{i}"}), ("read_file", {"path": f"a/f{i}.py"}), ("grep_code", {"regex": f"m{i}_\\d+_7\"", "path_glob": f"a/f{i}.py"}), ("search_text", {"query": f"файл{i}"}), ("get_callers", {"function_name": f"fn_{i}"}), ("find_symbol", {"name": f"fn_{i}"})])
        b = time.time(); before = version[i]
        try: st, t, _ = rpc(c, {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": dict(args, repo="r")}}, sid)
        except Exception as e: bad.append((tool, i, "связь: " + repr(e))); c.close(); continue
        slow[n] = max(slow[n], time.time() - b); count[n] += 1
        if st != 200 or '"error"' in t or '\\"error\\"' in t: bad.append((tool, i, t[:300])); continue
        if tool in ("get_function", "read_file"):
            vs = set(re.findall(rf"m{i}_(\d+)_", t)); ks = len(re.findall(rf"m{i}_\d+_\d+", t))
            if len(vs) != 1 or ks not in (30, 60): bad.append((tool, i, f"версии {vs}, строк {ks} {t[:200]}")); continue
            v = int(vs.pop())
            if v < seen.get(i, 0): bad.append((tool, i, f"назад: {v} после {seen[i]}"))
            if v > version[i]: bad.append((tool, i, "из будущего"))
            seen[i] = max(v, seen.get(i, 0))
        elif tool == "get_callers" and f"пара_{i}" not in t: bad.append((tool, i, t[:200]))
        elif tool == "find_symbol" and f"a/f{i}.py" not in t: bad.append((tool, i, t[:200]))
def editor():
    rnd = random.Random(99); extra = 0
    while time.time() < stop:
        for i in ([rnd.randrange(N)] if rnd.random() < 0.95 else rnd.sample(range(N), 150)):
            version[i] += 1; put(i, version[i])
        if rnd.random() < 0.3:
            extra += 1; open(f"{R}/b/x{extra}.py", "w").write(f"def extra_{extra}():\n    pass\n")
            if extra > 50: os.remove(f"{R}/b/x{extra-50}.py")
        time.sleep(rnd.random() * 0.1)
def info(p):
    m = int(next(l for l in open(f"/proc/{p.pid}/status") if l.startswith("VmRSS")).split()[1]) // 1024
    return m, len(os.listdir(f"/proc/{p.pid}/fd")), len(os.listdir(f"/proc/{p.pid}/task"))
ts = [threading.Thread(target=client, args=(n,)) for n in range(clients)] + [threading.Thread(target=editor)]
for t in ts: t.start()
while time.time() < stop:
    time.sleep(max(1, seconds / 8)); print(f"осталось {max(0, stop-time.time()):.0f} с, вызовов {sum(count)}, правок {sum(version)}, ошибок {len(bad)}; serve {info(sv)}, демон {info(d)}", flush=True)
for t in ts: t.join()
time.sleep(3); final = 0
c = http.client.HTTPConnection("127.0.0.1", port, timeout=60); st, t, sid = rpc(c, {"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}); rpc(c, {"jsonrpc": "2.0", "method": "notifications/initialized"}, sid)
for i in range(N):
    st, t, _ = rpc(c, {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "get_function", "arguments": {"repo": "r", "name": f"fn_{i}"}}}, sid)
    if f"m{i}_{version[i]}_29" not in t: final += 1
print(f"ИТОГ вызовов {sum(count)}, правок {sum(version)}, ошибок {len(bad)}, не догнал в конце {final}, самый долгий ответ {max(slow):.2f} с; живы: serve {sv.poll() is None}, демон {d.poll() is None}")
for b in bad[:12]: print("  ", b)
sv.terminate(); d.terminate(); sv.wait(); d.wait(); shutil.rmtree(W)
