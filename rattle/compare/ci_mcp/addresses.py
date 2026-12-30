#!/usr/bin/env python3
"""Сверка списка разрешённых адресов: serve с serve.toml, запросы с двух адресов машины.

    python3 -I rattle/compare/ci_mcp/addresses.py ОРИГИНАЛ ПОРТ РАБОЧАЯ_ПАПКА

Нужен адрес машины, отличный от 127.0.0.1: запросы на него приходят с него же."""

import http.client
import os
import shutil
import socket
import subprocess
import sys
import time
from pathlib import Path

LOCAL = "127.0.0.1"
HELLO = ('{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18",'
         '"capabilities":{},"clientInfo":{"name":"t","version":"1"}}}')
REQUESTS = [("GET", "/cache-stats"), ("POST", "/mcp"), ("GET", "/zzz"), ("POST", "/dedup-reset")]


def own_address():
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        # Пакеты не отправляются: система только выбирает интерфейс.
        probe.connect(("192.0.2.1", 9))
        return probe.getsockname()[0]


def free_port():
    with socket.socket() as probe:
        probe.bind((LOCAL, 0))
        return probe.getsockname()[1]


def ask(address, port, method, path):
    headers = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
    connection = http.client.HTTPConnection(address, port, timeout=10)
    try:
        connection.request(method, path, body=HELLO if method == "POST" else None, headers=headers)
        reply = connection.getresponse()
        return reply.status, reply.getheader("content-type"), "" if reply.status == 200 else reply.read(200)
    except OSError as error:
        return type(error).__name__
    finally:
        connection.close()


def wait_port(own, port):
    for _ in range(200):
        for address in (LOCAL, own):
            try:
                socket.create_connection((address, port), 1).close()
                return
            except OSError:
                pass
        time.sleep(0.05)
    sys.exit("serve не отвечает")


def answers(program, home, own):
    shutil.rmtree(home, ignore_errors=True)
    out = {}
    for me in (LOCAL, own):
        base = home / me
        (base / "r").mkdir(parents=True)
        (base / "r" / "a.py").write_text("def f():\n    pass\n")
        (base / "daemon.toml").write_text(f'[[paths]]\npath = "{base}/r"\nalias = "r"\n')
        (base / "serve.toml").write_text(f'[me]\nip = "{me}"\n[[paths]]\nalias = "r"\nip = "{me}"\n')
        env = dict(os.environ, CODE_INDEX_HOME=str(base), HOME=str(base))
        for host in ([], ["--host", "0.0.0.0"]):
            port = free_port()
            with open(base / "out.txt", "a") as log:
                command = [program, "serve", "--transport", "http", "--port", str(port), *host]
                server = subprocess.Popen(command, env=env, stdout=log, stderr=log)
            try:
                wait_port(own, port)
                for address in (LOCAL, own):
                    for method, path in REQUESTS:
                        out[me, *host, address, path] = ask(address, port, method, path)
            finally:
                server.terminate()
                server.wait()
    return out


def main():
    own, work = own_address(), Path(sys.argv[3]).resolve()
    left, right = answers(sys.argv[1], work / "orig", own), answers(sys.argv[2], work / "port", own)
    wrong = 0
    for case, was in left.items():
        if right[case] != was:
            wrong += 1
            print("РАЗНИЦА", case, "\n  оригинал:", was, "\n  порт:    ", right[case])
    print(f"совпало {len(left) - wrong}, различий {wrong}")


if __name__ == "__main__":
    main()
