"""Клиент для test.sh: HTTPS к 127.0.0.1 с проверкой сертификата и вызовы инструментов MCP."""
import http.client, json, socket, ssl

HEAD = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}


def ask(name, port, root, method, path, headers, body=None):
    """Статус, номер сеанса и текст ответа. `root` — корень сертификатов, без него — простой HTTP."""
    raw = socket.create_connection(("127.0.0.1", int(port)), 20)
    link = http.client.HTTPConnection(name, int(port), timeout=20)
    link.sock = ssl.create_default_context(cafile=root).wrap_socket(raw, server_hostname=name) if root else raw
    link.request(method, path, body, headers)
    reply = link.getresponse()
    text = reply.read().decode()
    link.close()
    return reply.status, reply.getheader("mcp-session-id"), text


def session(name, port, root, token):
    """Открывает сеанс и возвращает функцию, которая вызывает инструмент."""
    head = dict(HEAD, Authorization=f"Bearer {token}")

    def post(body):
        return ask(name, port, root, "POST", "/mcp", head, json.dumps(body))

    client = {"name": "test", "version": "0"}
    hello = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": client}
    status, own, text = post({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": hello})
    assert status == 200 and own, (status, text)
    head["Mcp-Session-Id"] = own
    post({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def call(tool, **arguments):
        params = {"name": tool, "arguments": arguments}
        status, _, text = post({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": params})
        assert status == 200, (status, text)
        return [line for line in text.splitlines() if '"result"' in line or '"error"' in line][-1]

    return call
