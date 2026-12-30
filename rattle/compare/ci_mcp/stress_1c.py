"""Нагрузка на данные 1С под непрерывными правками: граф вызовов и слова должны быть цельными и догнать диск в конце.

    python3 stress_1c.py ПРОГРАММА СЕКУНД КЛИЕНТОВ

Каждый общий модуль — процедура с 30 вызовами, в именах которых номер версии. Смесь версий, старая версия после новой, ошибка и обрыв связи
считаются ошибками. По ходу печатаются память, открытые файлы и потоки serve и демона."""
import http.client, json, os, random, re, shutil, socket, subprocess, sys, tempfile, threading, time
prog, seconds, clients = os.path.abspath(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3]); N = 400
W = tempfile.mkdtemp(prefix="stress"); R = W + "/r"; os.makedirs(R)
s = socket.socket(); s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]; s.close()
version = [0] * N; lock = threading.Lock()
BOM = "\ufeff"; XML = '<?xml version="1.0" encoding="UTF-8"?>\n<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses" version="2.17">'
def text(i, v): return BOM + f"// Модуль {i}\nПроцедура Главная{i}() Экспорт\n" + "".join(f"\tШаг{i}_{v}_{k}();\n" for k in range(30)) + f"\tМодуль{(i + 1) % N}.Главная{(i + 1) % N}();\nКонецПроцедуры\n\nПроцедура Слово{i}Версия{v}() Экспорт\nКонецПроцедуры\n"
def put(i, v):
    p = f"{R}/CommonModules/Модуль{i}/Ext/Module.bsl"; os.makedirs(os.path.dirname(p), exist_ok=True); open(p + ".tmp", "w").write(text(i, v)); os.rename(p + ".tmp", p)
for i in range(N): os.makedirs(f"{R}/CommonModules", exist_ok=True); open(f"{R}/CommonModules/Модуль{i}.xml", "w").write(f"{XML}<CommonModule uuid=\"00000000-0000-0000-0000-{i:012}\"><Properties><Name>Модуль{i}</Name><Server>true</Server></Properties></CommonModule></MetaDataObject>")
open(R + "/Configuration.xml", "w").write(f'{XML}<Configuration uuid="10000000-0000-0000-0000-000000000000"><Properties><Name>Нагрузка</Name></Properties><ChildObjects>' + "".join(f"<CommonModule>Модуль{i}</CommonModule>" for i in range(N)) + "</ChildObjects></Configuration></MetaDataObject>")
for i in range(N): put(i, 0)
open(W + "/daemon.toml", "w").write(f'[daemon]\nhttp_port = 0\n[mcp]\ndedup_enabled = false\n[[paths]]\npath = "{R}"\nalias = "r"\nlanguage = "bsl"\n')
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
        i = rnd.randrange(N); tool, args = rnd.choice([("get_callees", {"function_name": f"Главная{i}", "limit": 500}), ("bsl_sql", {"sql": f"SELECT callee_proc_name FROM proc_call_graph WHERE callee_proc_name LIKE '%Шаг{i}\\_%' ESCAPE '\\' LIMIT 500"}), ("get_callers", {"function_name": f"Главная{i}"}), ("search_terms", {"query": f'"слово {i} версия"'}), ("get_object_structure", {"full_name": f"CommonModule.Модуль{i}"})])
        b = time.time(); before = version[i]
        try: st, t, _ = rpc(c, {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": dict(args, repo="r")}}, sid)
        except Exception as e: bad.append((tool, i, "связь: " + repr(e))); c.close(); continue
        slow[n] = max(slow[n], time.time() - b); count[n] += 1
        if st != 200 or '"error"' in t or '\\"error\\"' in t: bad.append((tool, i, t[:300])); continue
        if tool in ("get_callees", "bsl_sql"):
            vs = set(re.findall(rf"Шаг{i}_(\d+)_", t, re.I)); ks = len(set(re.findall(rf"Шаг{i}_\d+_\d+", t, re.I)))
            if len(vs) != 1 or ks != 30: bad.append((tool, i, f"версии {vs}, строк {ks} {t[:200]}")); continue
            v = int(vs.pop())
            if v < seen.get((tool, i), 0): bad.append((tool, i, f"назад: {v} после {seen[tool, i]}"))
            if v > version[i]: bad.append((tool, i, "из будущего"))
            seen[tool, i] = max(v, seen.get((tool, i), 0))
        elif tool == "get_callers" and f"Главная{(i - 1) % N}" not in t: bad.append((tool, i, t[:200]))
        elif tool == "search_terms" and len(set(re.findall(rf"Слово{i}Версия\d+", t))) != 1: bad.append((tool, i, t[:300]))
        elif tool == "get_object_structure" and f"Модуль{i}" not in t: bad.append((tool, i, t[:200]))
def editor():
    rnd = random.Random(99); extra = 0
    while time.time() < stop:
        for i in ([rnd.randrange(N)] if rnd.random() < 0.95 else rnd.sample(range(N), 150)):
            version[i] += 1; put(i, version[i])
        if rnd.random() < 0.1:
            extra += 1; os.makedirs(f"{R}/CommonModules/Новый{extra}/Ext"); open(f"{R}/CommonModules/Новый{extra}/Ext/Module.bsl", "w").write(BOM + f"Процедура Новая{extra}() Экспорт\n\tМодуль1.Главная1();\nКонецПроцедуры\n")
            if extra > 50: shutil.rmtree(f"{R}/CommonModules/Новый{extra-50}")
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
    st, t, _ = rpc(c, {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "get_callees", "arguments": {"repo": "r", "function_name": f"Главная{i}", "limit": 500}}}, sid)
    if f"Шаг{i}_{version[i]}_29" not in t: final += 1
print(f"ИТОГ вызовов {sum(count)}, правок {sum(version)}, ошибок {len(bad)}, не догнал в конце {final}, самый долгий ответ {max(slow):.2f} с; живы: serve {sv.poll() is None}, демон {d.poll() is None}")
for b in bad[:12]: print("  ", b)
sv.terminate(); d.terminate(); sv.wait(); d.wait(); shutil.rmtree(W)
