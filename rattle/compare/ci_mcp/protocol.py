#!/usr/bin/env python3
"""Сверка streamable HTTP порта с живым оригиналом: одни и те же байты обоим серверам.

    python3 -I rattle/compare/ci_mcp/protocol.py ОРИГИНАЛ ПОРТ РАБОЧАЯ_ПАПКА

Сравниваются статус, заголовки, важные клиенту, и события. Номера сессий у серверов разные,
поэтому в сценариях стоит $ID, а в ответах он вычёркивается.
"""

import json
import os
import re
import shutil
import socket
import subprocess
import sys
import time

KEPT = ("content-type", "allow", "cache-control", "x-accel-buffering", "mcp-session-id")
BOTH = "application/json, text/event-stream"
MODERN = "2026-07-28"
META = {
    "io.modelcontextprotocol/protocolVersion": MODERN,
    "io.modelcontextprotocol/clientInfo": {"name": "t", "version": "1"},
    "io.modelcontextprotocol/clientCapabilities": {},
}


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Server:
    def __init__(self, program, base):
        self.program, self.base, self.port = program, base, free_port()
        shutil.rmtree(base, ignore_errors=True)
        self.repo = os.path.join(base, "repo")
        self.home = os.path.join(base, "home")
        os.makedirs(self.repo)
        os.makedirs(self.home)
        self.write("a.py", "def foo():\n    return bar()\n\n\ndef bar():\n    return 1\n")
        self.write("notes.md", "# notes\nfoo\n")
        config = os.path.join(self.home, "daemon.toml")
        with open(config, "w") as f:
            f.write(f'[[paths]]\npath = "{self.repo}"\nalias = "r"\nlanguage = "python"\n')
        env = dict(os.environ, CODE_INDEX_HOME=self.home)
        subprocess.run([program, "index", self.repo], env=env, check=True, capture_output=True)
        log = open(os.path.join(base, "out.txt"), "w")
        self.daemon = subprocess.Popen([program, "daemon", "run"], env=env, stdout=log, stderr=log)
        self.wait_daemon()
        self.serve = subprocess.Popen(
            [program, "serve", "--transport", "http", "--port", str(self.port), "--config", config],
            env=env, stdout=log, stderr=log,
        )
        for _ in range(200):
            try:
                socket.create_connection(("127.0.0.1", self.port), 1).close()
                break
            except OSError:
                time.sleep(0.05)
        self.ids = {}

    def write(self, name, text):
        with open(os.path.join(self.repo, name), "w", encoding="utf-8") as f:
            f.write(text)
        os.utime(os.path.join(self.repo, name), (1700000000, 1700000000))

    def wait_daemon(self):
        for _ in range(400):
            try:
                info = json.load(open(os.path.join(self.home, "daemon.json")))
                with socket.create_connection(("127.0.0.1", info["http_port"]), 1) as s:
                    s.sendall(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                    text = b""
                    while part := s.recv(65536):
                        text += part
                if b'"status":"ready"' in text:
                    return
            except (OSError, ValueError):
                pass
            time.sleep(0.05)

    def stop(self):
        for process in (self.serve, self.daemon):
            process.terminate()
            process.wait()

    def send(self, method, path, headers, body, keep=None, listen=0.0):
        """Один запрос. `keep` запоминает номер сессии, `listen` — сколько слушать поток."""
        lines = [f"{method} {path} HTTP/1.1"]
        if not any(name.lower() == "host" for name, _ in headers):
            lines.append(f"Host: localhost:{self.port}")
        for name, value in headers:
            if value is None:
                continue
            for key, number in self.ids.items():
                value = value.replace("$" + key, number)
            lines.append(f"{name}: {value}".replace("$PORT", str(self.port)))
        if body is not None:
            lines.append(f"Content-Length: {len(body)}")
        lines.append("Connection: close")
        data = ("\r\n".join(lines) + "\r\n\r\n").encode("utf-8", "surrogateescape") + (body or b"")
        with socket.create_connection(("127.0.0.1", self.port), 5) as s:
            s.settimeout(listen or 20)
            answer = b""
            try:
                s.sendall(data)
                while part := s.recv(65536):
                    answer += part
            except (TimeoutError, socket.timeout):
                pass
            except OSError as error:
                answer = answer or type(error).__name__.encode()
        return self.read(answer, keep)

    def read(self, answer, keep):
        head, _, rest = answer.partition(b"\r\n\r\n")
        lines = head.decode("latin-1").split("\r\n")
        status = lines[0].split(" ")[1] if " " in lines[0] else lines[0]
        found = {}
        for line in lines[1:]:
            name, _, value = line.partition(":")
            found[name.strip().lower()] = value.strip()
        if keep and "mcp-session-id" in found:
            self.ids[keep] = found["mcp-session-id"]
        if found.get("transfer-encoding") == "chunked":
            rest = unchunk(rest)
        text = rest.decode("utf-8", "replace")
        kept = {name: found[name] for name in KEPT if name in found}
        if "mcp-session-id" in kept:
            kept["mcp-session-id"] = re.sub(r"[0-9a-f]", "x", kept["mcp-session-id"])
        return status, kept, self.clean(text)

    def clean(self, text):
        for number in self.ids.values():
            text = text.replace(number, "$ID")
        text = text.replace(self.base, "$BASE").replace(str(self.port), "$PORT")
        # Имя и версия сервера у порта свои.
        text = re.sub(r'"(serverInfo|io.modelcontextprotocol/serverInfo)":\{[^{}]*\}', '"serverInfo":$S', text)
        return re.sub(r"\d{4}-\d\d-\d\dT[0-9:.]+(\+00:00|Z)", "$TIME", text)


def unchunk(data):
    out = b""
    while data:
        size, _, data = data.partition(b"\r\n")
        try:
            count = int(size, 16)
        except ValueError:
            break
        if count == 0:
            break
        out += data[:count]
        data = data[count + 2:]
    return out


def rpc(method, params=None, number=1, **extra):
    message = {"jsonrpc": "2.0", "id": number, "method": method}
    if params is not None:
        message["params"] = params
    message.update(extra)
    return json.dumps(message, ensure_ascii=False).encode()


def note(method, params=None):
    message = {"jsonrpc": "2.0", "method": method}
    if params is not None:
        message["params"] = params
    return json.dumps(message).encode()


def hello(version="2025-06-18"):
    return rpc("initialize", {"protocolVersion": version, "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})


def call(name="stat_file", arguments=None, number=7, **extra):
    params = {"name": name, "arguments": arguments if arguments is not None else {"repo": "r", "path": "a.py"}}
    params.update(extra)
    return rpc("tools/call", params, number)


JSON = ("Content-Type", "application/json")
ACCEPT = ("Accept", BOTH)
ID = ("Mcp-Session-Id", "$ID")
V6 = ("MCP-Protocol-Version", "2025-06-18")
V7 = ("MCP-Protocol-Version", MODERN)


def modern(method, params=None, name=None, meta=META, headers=(), number=3):
    params = dict(params or {})
    if meta is not None:
        params["_meta"] = meta
    own = [ACCEPT, JSON, V7, ("Mcp-Method", method)]
    if name is not None:
        own.append(("Mcp-Name", name))
    return ("POST", "/mcp", own + list(headers), rpc(method, params, number))


def scenarios():
    """(имя, метод, путь, заголовки, тело, сохранить номер, слушать)."""
    out = []

    def add(name, method, path, headers, body=None, keep=None, listen=0.0):
        out.append((name, method, path, headers, body, keep, listen))

    post = lambda name, body, *more, **kw: add(name, "POST", "/mcp", [ACCEPT, JSON, *more], body, **kw)

    # Без сессии
    for method in ("GET", "PUT", "PATCH", "OPTIONS", "HEAD", "DELETE"):
        add(f"{method} /mcp", method, "/mcp", [])
    add("GET без сессии", "GET", "/mcp", [("Accept", "text/event-stream")])
    add("GET чужой Accept", "GET", "/mcp", [("Accept", "*/*")])
    add("GET новая версия", "GET", "/mcp", [("Accept", "text/event-stream"), V7])
    add("GET незнакомая версия", "GET", "/mcp", [("Accept", "text/event-stream"), ("MCP-Protocol-Version", "1999")])
    add("GET чужая сессия", "GET", "/mcp", [("Accept", "text/event-stream"), ("Mcp-Session-Id", "nope")])
    add("DELETE чужая сессия", "DELETE", "/mcp", [("Mcp-Session-Id", "nope")])
    add("DELETE новая версия", "DELETE", "/mcp", [V7, ("Mcp-Session-Id", "nope")])
    add("DELETE незнакомая версия", "DELETE", "/mcp", [("MCP-Protocol-Version", "x"), ("Mcp-Session-Id", "nope")])
    for path in ("/", "/nothing", "/mcp/", "/mcp/more", "/mcpx", "/health", "/reload", "/federate/x"):
        add(f"POST {path}", "POST", path, [ACCEPT, JSON], hello())
        add(f"GET {path}", "GET", path, [])

    # Host и Origin
    for host in ("evil.example", "localhost", "LOCALHOST:1", "127.0.0.1", "127.0.0.1:99", "[::1]", "[::1]:5", "::1", "", "a b",
                 "localhost.", "localhost:", "localhost:x", "user@localhost", "127.0.0.2"):
        add(f"Host {host!r}", "POST", "/mcp", [("Host", host), ACCEPT, JSON], hello())
    for origin in ("http://localhost:$PORT",):
        post(f"Origin {origin}", hello(), ("Origin", origin))

    # Accept и Content-Type
    for accept in (None, "*/*", "application/json", "text/event-stream", "application/json,text/event-stream;q=0",
                   "Application/JSON; q=0.5 , TEXT/event-stream", "application/*, text/*", "text/event-stream;q=0.0, application/json",
                   'application/json;x=",", text/event-stream'):
        add(f"Accept {accept}", "POST", "/mcp", [("Accept", accept), JSON], hello())
    for kind in (None, "text/plain", "application/json; charset=utf-8", "APPLICATION/JSON", "application/jsonx", "application/json, x"):
        add(f"Content-Type {kind}", "POST", "/mcp", [ACCEPT, ("Content-Type", kind)], hello())

    # Тело
    for name, body in {
        "пустое": b"", "не JSON": b"nope", "оборвано": b'{"jsonrpc":"2.0"', "хвост": hello() + b" x", "массив": b"[" + hello() + b"]",
        "число": b"1", "null": b"null", "без версии": b'{"id":1,"method":"ping"}', "версия 1.0": b'{"jsonrpc":"1.0","id":1,"method":"ping"}',
        "id null": b'{"jsonrpc":"2.0","id":null,"method":"ping"}', "id объект": b'{"jsonrpc":"2.0","id":{},"method":"ping"}',
        "id дробный": b'{"jsonrpc":"2.0","id":1.5,"method":"ping"}', "метод число": b'{"jsonrpc":"2.0","id":1,"method":5}',
        "ответ": b'{"jsonrpc":"2.0","id":1,"result":{}}', "ошибка": b'{"jsonrpc":"2.0","id":1,"error":{"code":1,"message":"x"}}',
        "запрос с ответом": b'{"jsonrpc":"2.0","id":1,"method":"ping","result":{}}', "не UTF-8": b'{"jsonrpc":"2.0","id":1,"method":"\xff"}',
        "BOM": b"\xef\xbb\xbf" + hello(), "уведомление": note("notifications/initialized"), "ping": rpc("ping"),
        "initialize без clientInfo": rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}}),
        "initialize без params": rpc("initialize"), "tools/list": rpc("tools/list"), "discover": rpc("server/discover", {}),
        "неизвестный": rpc("foo/bar"),
    }.items():
        post(f"тело: {name}", body)
    post("тело: слишком длинное", b'{"jsonrpc":"2.0","id":1,"method":"ping","params":{"x":"' + b"a" * (4 * 1024 * 1024) + b'"}}')

    # initialize
    for version in ("2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25", MODERN, "2030-01-01", "1999", ""):
        post(f"initialize {version!r}", hello(version))
    post("initialize заголовок совпал", hello(), V6)
    post("initialize заголовок другой", hello(), ("MCP-Protocol-Version", "2025-03-26"))
    post("initialize заголовок незнакомый", hello(), ("MCP-Protocol-Version", "x"))
    post("initialize новая версия", hello(MODERN), V7)
    post("initialize Mcp-Method", hello(MODERN), V7, ("Mcp-Method", "initialize"))
    post("initialize чужой Mcp-Method", hello(MODERN), V7, ("Mcp-Method", "ping"))
    post("initialize два Mcp-Method", hello(MODERN), V7, ("Mcp-Method", "initialize"), ("Mcp-Method", "initialize"))
    post("initialize с чужой сессией", hello(), ("Mcp-Session-Id", "nope"))

    # Сессия
    post("открыть", hello(), keep="ID")
    post("до initialized", rpc("tools/list", number=2), ID)
    post("initialized", note("notifications/initialized"), ID)
    for name, body in {
        "ping": rpc("ping", number=3), "ping строкой": rpc("ping", number="три"), "tools/list": rpc("tools/list", number=4),
        "tools/list курсор": rpc("tools/list", {"cursor": "x"}, 4), "повтор номера": rpc("ping", number=3),
        "второй initialize": hello(), "неизвестный": rpc("foo/bar", {"a": 1}), "resources/list": rpc("resources/list"),
        "prompts/get": rpc("prompts/get", {"name": "x"}), "logging": rpc("logging/setLevel", {"level": "info"}),
        "discover": rpc("server/discover", {}), "вызов": call(), "вызов без repo": call(arguments={"path": "a.py"}),
        "вызов: нет инструмента": call("nope"), "вызов: чужой repo": call(arguments={"repo": "zz", "path": "a.py"}),
        "вызов: лишний параметр": call(arguments={"repo": "r", "path": "a.py", "foo": 1}),
        "вызов: нет параметра": call(arguments={"repo": "r"}), "вызов без arguments": rpc("tools/call", {"name": "health"}),
        "вызов: arguments массив": rpc("tools/call", {"name": "stat_file", "arguments": []}), "вызов без имени": rpc("tools/call", {}),
        "отмена": note("notifications/cancelled", {"requestId": 7}), "уведомление": note("notifications/foo", {"x": 1}),
        "ответ": b'{"jsonrpc":"2.0","id":1,"result":{}}', "ошибка": b'{"jsonrpc":"2.0","id":1,"error":{"code":1,"message":"x"}}',
        "progress": call(_meta={"progressToken": 5}),
        "метод с result без id": b'{"jsonrpc":"2.0","method":"x","result":{}}',
        "метод с error без id": b'{"jsonrpc":"2.0","method":"x","error":{"code":1,"message":"x"}}',
        "ping без id": b'{"jsonrpc":"2.0","method":"ping"}', "ping без id, params текст": b'{"jsonrpc":"2.0","method":"ping","params":"a"}',
        "отмена, params число": b'{"jsonrpc":"2.0","method":"notifications/cancelled","params":5}',
        "отмена без params": b'{"jsonrpc":"2.0","method":"notifications/cancelled"}',
        "initialized, params массив": b'{"jsonrpc":"2.0","method":"notifications/initialized","params":[1]}',
        "ответ с дробным id": b'{"jsonrpc":"2.0","id":1.5,"result":{}}', "ответ, result число": b'{"jsonrpc":"2.0","id":1,"result":5}',
        "ошибка без id": b'{"jsonrpc":"2.0","error":{"code":1,"message":"x"}}', "ответ без id": b'{"jsonrpc":"2.0","result":{}}',
    }.items():
        post(f"сессия: {name}", body, ID, V6)
    post("сессия: без заголовка версии", rpc("ping"), ID)
    post("сессия: незнакомая версия", rpc("ping"), ID, ("MCP-Protocol-Version", "x"))
    post("сессия: другая знакомая версия", rpc("ping"), ID, ("MCP-Protocol-Version", "2025-03-26"))
    post("сессия: новая версия", rpc("ping"), ID, V7)
    post("сессия: _meta без заголовка", rpc("ping", {"_meta": {"io.modelcontextprotocol/protocolVersion": "2025-06-18"}}), ID)
    post("сессия: _meta совпал", rpc("ping", {"_meta": {"io.modelcontextprotocol/protocolVersion": "2025-06-18"}}), ID, V6)
    post("сессия: _meta другой", rpc("ping", {"_meta": {"io.modelcontextprotocol/protocolVersion": "2025-03-26"}}), ID, V6)
    post("сессия: _meta незнакомый", rpc("ping", {"_meta": {"io.modelcontextprotocol/protocolVersion": "x"}}), ID, ("MCP-Protocol-Version", "x"))
    post("сессия: полный _meta старой версии", rpc("ping", {"_meta": dict(META, **{"io.modelcontextprotocol/protocolVersion": "2025-06-18"})}), ID, V6)
    post("сессия: discover старой версии", rpc("server/discover", {"_meta": {"io.modelcontextprotocol/protocolVersion": "2025-06-18"}}), ID, V6)
    events = ("Accept", "text/event-stream")
    add("поток", "GET", "/mcp", [events, ID, V6], listen=1.0)
    add("поток: повтор с начала", "GET", "/mcp", [events, ID, V6, ("Last-Event-ID", "0")], listen=1.0)
    for number in ("0/0", "0/1", "1/1", "2/1", "9/1", "0/999", "5", "x", "1/x", "", "-1", "1/2/3", " 0/1 "):
        add(f"повтор ответа {number!r}", "GET", "/mcp", [events, ID, V6, ("Last-Event-ID", number)], listen=1.0)
    add("закрыть", "DELETE", "/mcp", [ID, V6])
    post("после закрытия", rpc("ping"), ID)
    add("поток после закрытия", "GET", "/mcp", [events, ID, V6], listen=1.0)
    add("закрыть ещё раз", "DELETE", "/mcp", [ID, V6])

    # Без сессии: версия 2026-07-28
    def add_modern(name, row):
        out.append((f"новая: {name}", *row, None, 0.0))

    add_modern("ping", modern("ping"))
    add_modern("discover", modern("server/discover"))
    add_modern("tools/list", modern("tools/list"))
    stat = {"name": "stat_file", "arguments": {"repo": "r", "path": "a.py"}}
    add_modern("вызов", modern("tools/call", stat, "stat_file"))
    add_modern("вызов: имя в base64", modern("tools/call", stat, "=?base64?c3RhdF9maWxl?="))
    add_modern("вызов: битый base64", modern("tools/call", stat, "=?base64?c3RhdF9maWx?="))
    add_modern("вызов: чужое имя", modern("tools/call", stat, "health"))
    add_modern("вызов: нет имени", modern("tools/call", stat))
    add_modern("вызов: два имени", modern("tools/call", stat, "stat_file", headers=[("Mcp-Name", "stat_file")]))
    add_modern("вызов: ошибка инструмента", modern("tools/call", {"name": "stat_file", "arguments": {"repo": "r"}}, "stat_file"))
    add_modern("вызов: нет инструмента", modern("tools/call", {"name": "nope"}, "nope"))
    add_modern("неизвестный метод", modern("foo/bar"))
    add_modern("resources/list", modern("resources/list"))
    add_modern("resources/read", modern("resources/read", {"uri": "x"}, "x"))
    add_modern("initialize внутри", modern("initialize", {"protocolVersion": MODERN, "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}))
    add_modern("нет _meta", modern("tools/list", meta=None))
    add_modern("неполный _meta", modern("tools/list", meta={"io.modelcontextprotocol/protocolVersion": MODERN}))
    add_modern("_meta без версии", modern("tools/list", meta={"io.modelcontextprotocol/clientCapabilities": {}}))
    add_modern("_meta не объект", modern("tools/list", meta=5))
    add_modern("незнакомая версия", ("POST", "/mcp", [ACCEPT, JSON, ("MCP-Protocol-Version", "2030-01-01"), ("Mcp-Method", "tools/list")],
                                     rpc("tools/list", {"_meta": dict(META, **{"io.modelcontextprotocol/protocolVersion": "2030-01-01"})})))
    own = rpc("tools/list", {"_meta": META})
    add_modern("нет Mcp-Method", ("POST", "/mcp", [ACCEPT, JSON, V7], own))
    add_modern("чужой Mcp-Method", ("POST", "/mcp", [ACCEPT, JSON, V7, ("Mcp-Method", "ping")], own))
    add_modern("два Mcp-Method", ("POST", "/mcp", [ACCEPT, JSON, V7, ("Mcp-Method", "tools/list"), ("Mcp-Method", "tools/list")], own))
    add_modern("нет заголовка версии", ("POST", "/mcp", [ACCEPT, JSON], own))
    add_modern("заголовок старой версии", ("POST", "/mcp", [ACCEPT, JSON, V6], own))
    add_modern("уведомление", ("POST", "/mcp", [ACCEPT, JSON, V7, ("Mcp-Method", "notifications/x")], note("notifications/x")))
    add_modern("уведомление без Mcp-Method", ("POST", "/mcp", [ACCEPT, JSON, V7], note("notifications/x")))
    add_modern("ответ клиента", ("POST", "/mcp", [ACCEPT, JSON, V7], b'{"jsonrpc":"2.0","id":1,"result":{}}'))
    add_modern("discover без версии в заголовке", ("POST", "/mcp", [ACCEPT, JSON], rpc("server/discover", {"_meta": META})))
    add_modern("discover старой версии", ("POST", "/mcp", [ACCEPT, JSON, V6],
                                          rpc("server/discover", {"_meta": {"io.modelcontextprotocol/protocolVersion": "2025-06-18"}})))

    # Служебные адреса
    for path, bodies in {
        "/mark-dirty": [b'{"repo":"r","files":[{"path":"a.py","mtime":1},{"path":"b"},{"mtime":2},5]}', b'{"base":"r"}', b"{}", b"[]", b"5",
                        b'{"repo":5,"files":5}', b"nope", b""],
        "/invalidate": [b'{"all":true}', b'{"repo":"r"}', b'{"repo":"r","file_paths":["a.py",5]}', b"{}", b"{"],
        "/dedup-reset": [b"", b"{}", b"nope"],
    }.items():
        for body in bodies:
            add(f"{path} {body[:40]!r}", "POST", path, [JSON], body)
        add(f"{path} без типа", "POST", path, [], b"{}")
        add(f"{path} чужой тип", "POST", path, [("Content-Type", "text/plain")], b"{}")
        add(f"GET {path}", "GET", path, [])
        add(f"DELETE {path}", "DELETE", path, [])
    add("POST /cache-stats", "POST", "/cache-stats", [], b"")
    add("HEAD /cache-stats", "HEAD", "/cache-stats", [])
    return out


def compare_text(left, right):
    """Ответ JSON сравнивается с порядком ключей, счётчики кэша — нет: его у порта нет."""
    if left == right:
        return True
    try:
        a, b = json.loads(left), json.loads(right)
    except ValueError:
        return False
    if isinstance(a, dict) and "misses" in a:
        for value in (a, b):
            for key in ("enabled", "entries", "hits", "misses", "invalidations", "dirty_files", "dedup_sessions", "session_recovery"):
                value.pop(key, None)
        return a == b
    if isinstance(a, dict) and "removed" in a:
        return {**a, "removed": 0} == {**b, "removed": 0}
    return False


def main():
    original, port, work = sys.argv[1:4]
    servers = [Server(original, os.path.join(work, "original")), Server(port, os.path.join(work, "port"))]
    same, different = 0, []
    try:
        for name, method, path, headers, body, keep, listen in scenarios():
            left, right = (server.send(method, path, headers, body, keep, listen) for server in servers)
            if left[:2] == right[:2] and compare_text(left[2], right[2]):
                same += 1
                continue
            different.append(name)
            print(f"РАЗНИЦА {name}\n  оригинал: {left}\n  порт:     {right}")
    finally:
        for server in servers:
            server.stop()
    print(f"совпало {same}, различий {len(different)}: {different}")


if __name__ == "__main__":
    main()
