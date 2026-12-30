#!/usr/bin/env python3
"""Сервер MCP, который ничего не ищет: на любой вызов возвращает сам вопрос и пустой список.

Нужен, чтобы проверить приёмку (`acceptance.py --self-check`): такой сервер обязан провалить всё.
"""

import json
import sys

import acceptance


def reply(method, params):
    if method == "initialize":
        return {"protocolVersion": params["protocolVersion"], "capabilities": {}, "serverInfo": {"name": "stub", "version": "0"}}
    if method == "tools/list":
        return {"tools": [{"name": name} for name in acceptance.base.tool_arguments()]}
    found = dict(params["arguments"], tool=params["name"], arguments=params["arguments"], found=False, count=0, results=[])
    return {"content": [{"type": "text", "text": json.dumps({"result": found}, ensure_ascii=False)}]}


if __name__ == "__main__":
    for line in sys.stdin:
        message = json.loads(line)
        if "id" in message:
            answer = {"jsonrpc": "2.0", "id": message["id"], "result": reply(message["method"], message["params"])}
            print(json.dumps(answer, ensure_ascii=False), flush=True)
