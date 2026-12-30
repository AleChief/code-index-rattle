"""Клиент MCP по stdio."""
import json
import os
import subprocess


class Server:
    def __init__(self, command, home, env=None):
        full = dict(os.environ, CODE_INDEX_HOME=home, RUST_LOG="error", GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1")
        full.update(env or {})
        self.process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=full)
        self.number = 0
        self.ask("initialize", {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "compare", "version": "1"}})
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message):
        self.process.stdin.write(json.dumps(message, ensure_ascii=False).encode() + b"\n")
        self.process.stdin.flush()

    def ask(self, method, params):
        self.number += 1
        self.send({"jsonrpc": "2.0", "id": self.number, "method": method, "params": params})
        while True:
            line = self.process.stdout.readline()
            if not line:
                raise EOFError("сервер закрыл вывод")
            message = json.loads(line)
            if message.get("id") == self.number:
                return message

    def call(self, name, args):
        return self.ask("tools/call", {"name": name, "arguments": args})

    def close(self):
        self.process.stdin.close()
        self.process.wait()
