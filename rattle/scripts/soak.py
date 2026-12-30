#!/usr/bin/env python3
"""Долгий прогон: часы нагрузки и правок, демон время от времени убит `kill -9`. Код 0 или 1.

    python3 -I soak.py ПРОГРАММА МИНУТ КЛИЕНТОВ [ЖУРНАЛ.csv [ПРОСТОЙ_СЕК [KILL_СЕК]]]

ПРОСТОЙ_СЕК — `idle_sec` брошенной сессии (по умолчанию как у сервера, час); с малым значением сессии чистятся много раз
за прогон, и рост памяти после первых минут уже нельзя списать на них.
KILL_СЕК — как часто убивать демон через `kill -9` (по умолчанию раз в 300 с).

Как `compare/ci_mcp/stress.py`, только дольше и жёстче:
- КЛИЕНТОВ потоков по HTTP вызывают инструменты; каждые 500 вызовов клиент открывает новую сессию;
- правщик всё время переписывает файлы, добавляет и удаляет лишние;
- каждые 5 минут демон убит `kill -9` и запущен снова: до `ready` не дольше 2 минут;
- каждую минуту память, открытые файлы и потоки serve и демона идут в ЖУРНАЛ.csv;
- ответы дольше 0,5 с печатаются в конце: когда, какой инструмент и сколько прошло после последнего `kill -9`.

Ошибка — ответ с ошибкой, обрыв связи, смесь версий в одном ответе, версия назад или из будущего, демон не поднялся.
В конце индекс должен догнать диск: у каждого файла последняя версия, лишних файлов столько, сколько лежит.
Утечка — память serve в последней пятой части прогона больше, чем во второй пятой, на 20 % и на 30 МБ разом,
или открытых файлов и потоков serve в конце больше, чем в начале, больше чем на 20."""
import http.client, json, os, random, re, shutil, signal, socket, statistics, subprocess, sys, tempfile, threading, time

prog, minutes, clients = os.path.abspath(sys.argv[1]), float(sys.argv[2]), int(sys.argv[3])
csv_path = sys.argv[4] if len(sys.argv) > 4 else None
idle = int(sys.argv[5]) if len(sys.argv) > 5 else None
N, SAMPLE_EVERY = 400, 60
KILL_EVERY = int(sys.argv[6]) if len(sys.argv) > 6 else 300
W = tempfile.mkdtemp(prefix="soak")
R = W + "/r"
os.makedirs(R + "/a")
os.makedirs(R + "/b")
s = socket.socket()
s.bind(("127.0.0.1", 0))
port = s.getsockname()[1]
s.close()
version = [0] * N
extras = set()
bad, count, slow, sessions = [], [0] * clients, [0.0] * clients, [0]
SLOW = 0.5
slowest = []
last_kill = [0.0]
lock = threading.Lock()


def note(*item):
    with lock:
        bad.append(item + (f"через {time.time() - last_kill[0]:.1f} с после kill -9",) if last_kill[0] else item)


def text(i, v):
    return (f'"""файл{i} версия{v}"""\n\n\ndef fn_{i}():\n    """док{i} v{v}"""\n'
            + "".join(f'    step_{i}("m{i}_{v}_{k}")\n' for k in range(30)) + "\n\ndef пара_%d():\n    fn_%d()\n" % (i, i))


def put(i, v):
    p = f"{R}/a/f{i}.py"
    with open(p + ".tmp", "w") as f:
        f.write(text(i, v))
    os.rename(p + ".tmp", p)


for i in range(N):
    put(i, 0)
with open(W + "/daemon.toml", "w") as f:
    f.write(f'[daemon]\nhttp_port = 0\n[mcp]\ndedup_enabled = false\n')
    if idle:
        f.write(f'[mcp.sessions]\nidle_sec = {idle}\nretention_sec = {idle}\ncleanup_sec = {max(1, idle // 2)}\n')
    f.write(f'[[paths]]\npath = "{R}"\nalias = "r"\nlanguage = "python"\n')
env = dict(os.environ, HOME=W, CODE_INDEX_HOME=W)
env.pop("CODE_INDEX_DATA_DIR", None)
log = open(W + "/log", "w")
daemon = [None]


def ready():
    out = subprocess.run([prog, "daemon", "status", "--json"], env=env, capture_output=True, text=True).stdout
    return '"ready"' in out


def start_daemon(limit):
    daemon[0] = subprocess.Popen([prog, "daemon", "run"], env=env, stdout=log, stderr=log)
    began = time.time()
    while time.time() - began < limit:
        if ready():
            return time.time() - began
        if daemon[0].poll() is not None:
            return None
        time.sleep(0.1)
    return None


if start_daemon(300) is None:
    print("ИТОГ: демон не построил индекс")
    sys.exit(1)
serve = subprocess.Popen([prog, "serve", "--transport", "http", "--port", str(port), "--config", W + "/daemon.toml"],
                         env=env, stdout=log, stderr=log)
began = time.time()
stop = began + minutes * 60


def rpc(c, body, sid=None):
    h = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
    if sid:
        h["Mcp-Session-Id"] = sid
    c.request("POST", "/mcp", json.dumps(body), h)
    r = c.getresponse()
    t = r.read().decode()
    for line in t.splitlines():
        if line.startswith("data:") and len(line) > 6:
            t = line[5:]
    return r.status, t, r.getheader("mcp-session-id")


def connect():
    for _ in range(200):
        try:
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=60)
            _, _, sid = rpc(c, {"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
                "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "soak", "version": "1"}}})
            rpc(c, {"jsonrpc": "2.0", "method": "notifications/initialized"}, sid)
            with lock:
                sessions[0] += 1
            return c, sid
        except OSError:
            time.sleep(0.05)
    raise RuntimeError("serve не отвечает")


def client(n):
    rnd = random.Random(n)
    seen = {}
    c, sid = connect()
    while time.time() < stop:
        if count[n] and count[n] % 500 == 0:
            c.close()
            c, sid = connect()
        i = rnd.randrange(N)
        tool, args = rnd.choice([
            ("get_function", {"name": f"fn_{i}"}), ("read_file", {"path": f"a/f{i}.py"}),
            ("grep_code", {"regex": f"m{i}_\\d+_7\"", "path_glob": f"a/f{i}.py"}), ("search_text", {"query": f"файл{i}"}),
            ("get_callers", {"function_name": f"fn_{i}"}), ("find_symbol", {"name": f"fn_{i}"}),
            ("list_files", {"pattern": "b/*.py"}), ("get_call_tree", {"root": f"пара_{i}", "max_depth": 2})])
        b = time.time()
        try:
            st, t, _ = rpc(c, {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                               "params": {"name": tool, "arguments": dict(args, repo="r")}}, sid)
        except Exception as e:
            note(round(time.time() - began), tool, i, "связь: " + repr(e))
            c.close()
            c, sid = connect()
            continue
        took = time.time() - b
        slow[n] = max(slow[n], took)
        count[n] += 1
        if took >= SLOW:
            with lock:
                slowest.append((round(b - began, 1), round(took, 2), tool, i, round(b - last_kill[0], 1)))
        if st != 200 or '"error"' in t or '\\"error\\"' in t:
            note(round(time.time() - began), tool, i, t[:300])
            continue
        if tool in ("get_function", "read_file"):
            vs = set(re.findall(rf"m{i}_(\d+)_", t))
            ks = len(re.findall(rf"m{i}_\d+_\d+", t))
            if len(vs) != 1 or ks not in (30, 60):
                note(round(time.time() - began), tool, i, f"версии {vs}, строк {ks} {t[:200]}")
                continue
            v = int(vs.pop())
            if v < seen.get(i, 0):
                note(round(time.time() - began), tool, i, f"назад: {v} после {seen[i]}")
            if v > version[i]:
                note(round(time.time() - began), tool, i, "из будущего")
            seen[i] = max(v, seen.get(i, 0))
        elif tool == "get_callers" and f"пара_{i}" not in t:
            note(round(time.time() - began), tool, i, t[:200])
        elif tool == "find_symbol" and f"a/f{i}.py" not in t:
            note(round(time.time() - began), tool, i, t[:200])
    c.close()


def editor():
    rnd = random.Random(99)
    extra = 0
    while time.time() < stop:
        for i in ([rnd.randrange(N)] if rnd.random() < 0.95 else rnd.sample(range(N), 150)):
            version[i] += 1
            put(i, version[i])
        if rnd.random() < 0.3:
            extra += 1
            with open(f"{R}/b/x{extra}.py", "w") as f:
                f.write(f"def extra_{extra}():\n    pass\n")
            extras.add(extra)
            if extra > 50:
                os.remove(f"{R}/b/x{extra - 50}.py")
                extras.discard(extra - 50)
        time.sleep(rnd.random() * 0.1)


kills = []


def killer():
    while time.time() + KILL_EVERY < stop:
        time.sleep(KILL_EVERY)
        old = daemon[0]
        rss = info(old)[0]
        last_kill[0] = time.time()
        old.send_signal(signal.SIGKILL)
        old.wait()
        took = start_daemon(120)
        kills.append((round(time.time() - began), rss, took))
        if took is None:
            note(round(time.time() - began), "daemon", -1, "после kill -9 не дошёл до ready за 2 минуты")
            return


def info(p):
    try:
        m = int(next(line for line in open(f"/proc/{p.pid}/status") if line.startswith("VmRSS")).split()[1]) // 1024
        return m, len(os.listdir(f"/proc/{p.pid}/fd")), len(os.listdir(f"/proc/{p.pid}/task"))
    except (OSError, StopIteration):
        return 0, 0, 0


samples = []
ts = [threading.Thread(target=client, args=(n,)) for n in range(clients)]
ts += [threading.Thread(target=editor), threading.Thread(target=killer)]
for t in ts:
    t.start()
out = open(csv_path, "w") if csv_path else None
if out:
    out.write("секунда,вызовов,правок,ошибок,serve_мб,serve_файлов,serve_потоков,демон_мб,демон_файлов,демон_потоков\n")
while time.time() < stop:
    time.sleep(min(SAMPLE_EVERY, max(0.1, stop - time.time())))
    row = (round(time.time() - began), sum(count), sum(version), len(bad)) + info(serve) + info(daemon[0])
    samples.append(row)
    if out:
        out.write(",".join(map(str, row)) + "\n")
        out.flush()
    print(f"{row[0] // 60} мин: вызовов {row[1]}, правок {row[2]}, ошибок {row[3]}; serve {row[4:7]}, демон {row[7:10]}",
          flush=True)
for t in ts:
    t.join()

# Индекс догоняет диск.
behind = N
for _ in range(60):
    time.sleep(1)
    c, sid = connect()
    behind = 0
    for i in range(N):
        _, t, _ = rpc(c, {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                          "params": {"name": "get_function", "arguments": {"repo": "r", "name": f"fn_{i}"}}}, sid)
        if f"m{i}_{version[i]}_29" not in t:
            behind += 1
    _, t, _ = rpc(c, {"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                      "params": {"name": "get_stats", "arguments": {"repo": "r"}}}, sid)
    c.close()
    files = re.search(r'total_files\\?":(\d+)', t)
    files = int(files.group(1)) if files else -1
    if behind == 0 and files == N + len(extras):
        break

failed = []
fifth = max(1, len(samples) // 5)
second = statistics.median(r[4] for r in samples[fifth:2 * fifth]) if len(samples) >= 5 else 0
last = statistics.median(r[4] for r in samples[-fifth:]) if len(samples) >= 5 else 0
if len(samples) >= 5 and last > second * 1.2 and last - second > 30:
    failed.append(f"память serve росла: {second} МБ → {last} МБ")
if samples and samples[-1][5] > samples[0][5] + 20:
    failed.append(f"открытых файлов serve было {samples[0][5]}, стало {samples[-1][5]}")
if samples and samples[-1][6] > samples[0][6] + 20:
    failed.append(f"потоков serve было {samples[0][6]}, стало {samples[-1][6]}")
if bad:
    failed.append(f"ошибок в ответах {len(bad)}")
if behind or files != N + len(extras):
    failed.append(f"индекс не догнал диск: отстало {behind} файлов, файлов в индексе {files}, на диске {N + len(extras)}")
alive = serve.poll() is None and daemon[0].poll() is None
if not alive:
    failed.append("serve или демон умер")
print(f"ИТОГ: {minutes:.0f} мин, клиентов {clients}, вызовов {sum(count)}, сессий {sessions[0]}, правок {sum(version)}, "
      f"kill -9 {len(kills)} (до ready самое долгое {max((k[2] or 0) for k in kills) if kills else 0:.1f} с), "
      f"самый долгий ответ {max(slow):.2f} с")
if samples:
    print(f"  serve: память {samples[0][4]} → {samples[-1][4]} МБ (медиана второй пятой {second}, последней {last}), "
          f"файлов {samples[0][5]} → {samples[-1][5]}, потоков {samples[0][6]} → {samples[-1][6]}")
if kills:
    print(f"  демон перед kill -9: память {min(k[1] for k in kills)}–{max(k[1] for k in kills)} МБ")
if slowest:
    print(f"  ответов дольше {SLOW} с: {len(slowest)} (секунда, длительность, инструмент, файл, с после kill -9):")
    for item in sorted(slowest, key=lambda s: -s[1])[:20]:
        print("    ", item)
for b in bad[:12]:
    print("  ", b)
print("  " + ("всё прошло" if not failed else "НЕ ПРОШЛО: " + "; ".join(failed)))
serve.terminate()
daemon[0].terminate()
serve.wait()
daemon[0].wait()
if failed:
    print(f"  журнал serve и демона оставлен: {W}/log")
else:
    shutil.rmtree(W)
sys.exit(1 if failed else 0)
