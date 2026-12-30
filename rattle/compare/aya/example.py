#!/usr/bin/env python3
"""Открытый пример mcp1c-aya-bench (olymp2/example) под Linux: порт и оригинал отвечают на одни и те же вопросы. Код 0 или 1.

    python3 -I rattle/compare/aya/example.py AYA ОРИГИНАЛ ПОРТ [РАБОЧАЯ_ПАПКА]

AYA - клон https://github.com/AleChief/mcp1c-aya-bench. Его стенд написан под Windows (robocopy, привязка к ядрам, .exe),
поэтому здесь своя обвязка, а вопросы, адаптеры `adapters_regsorm.py` и подсчёт `scoring.py` берутся из него как есть, без правок.
- 15 вопросов `questions.json` о конфигурации `dump/base` и расширении `dump/ext`: раскладка как у code-index-mcp в стенде
  (`base/` и `extensions/<Имя>/`, один индекс на обе части), каждый вариант каждой операции адаптера;
- 7 вопросов `external-questions.json` о внешней обработке `external/`: она лежит среди обработок конфигурации
  (`base/DataProcessors`), как `external_run.py` делает для code-index-mcp.
Программа индексирует папку демоном (`daemon run`) и отвечает по stdio. Итог: вердикт оригинала и порта на каждый вариант и
сравнение их ответов в том виде, в каком их сравнивает стенд (`scoring.canon_for_compare`)."""
import json, os, shutil, subprocess, sys, tempfile, time
from pathlib import Path

AYA, ORIGINAL, PORT = (Path(p).resolve() for p in sys.argv[1:4])
WORK = Path(sys.argv[4]) if len(sys.argv) > 4 else Path(tempfile.mkdtemp(prefix="aya-"))
OLYMP = AYA / "olymp2"
EXAMPLE = OLYMP / "example"
sys.path.insert(0, str(OLYMP))
import probe as P                     # noqa: E402  ask(): вызовы варианта, подсчёт, строка ответа
import scoring as W                   # noqa: E402
import external as X                  # noqa: E402
import adapters_regsorm               # noqa: E402

ADAPTERS = adapters_regsorm.ADAPTERS
EXT_NAME = "ДатчикиТеплиц"


class Reply:
    def __init__(self, ok, text, structured):
        self.ok, self.text, self.structured = ok, text, structured
        self.is_error, self.timed_out, self.protocol_error = not ok, False, None


class Client:
    """`serve --transport stdio` одной программы; call() как у клиента стенда."""

    def __init__(self, program, config, env):
        self.proc = subprocess.Popen([str(program), "serve", "--transport", "stdio", "--config", str(config)],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env,
                                     text=True, encoding="utf-8")
        self.next = 1
        self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                    "clientInfo": {"name": "aya-example", "version": "0"}})
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
        self.proc.stdin.flush()

    def request(self, method, params):
        number = self.next
        self.next += 1
        self.proc.stdin.write(json.dumps({"jsonrpc": "2.0", "id": number, "method": method, "params": params},
                                         ensure_ascii=False) + "\n")
        self.proc.stdin.flush()
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError(f"сервер закрыл вывод на {method}")
            message = json.loads(line)
            if message.get("id") == number:
                return message

    def call(self, tool, args, timeout=900):
        message = self.request("tools/call", {"name": tool, "arguments": args})
        if "error" in message:
            return Reply(False, json.dumps(message["error"], ensure_ascii=False), None)
        result = message["result"]
        text = "".join(part.get("text", "") for part in result.get("content", []))
        return Reply(not result.get("isError"), text, result.get("structuredContent"))

    def close(self):
        self.proc.stdin.close()
        try:
            self.proc.wait(10)
        except subprocess.TimeoutExpired:
            self.proc.kill()


class Stand:
    """Папка, демон и сервер одной программы."""

    def __init__(self, who, program, ws):
        self.who, self.program, self.ws = who, program, ws
        self.home = ws.parent / f"{ws.name}-home"
        self.home.mkdir(parents=True)
        self.config = self.home / "daemon.toml"
        self.config.write_text(f'[daemon]\nhttp_port = 0\n[mcp]\ndedup_enabled = false\n[[paths]]\npath = "{ws}"\n'
                               'language = "bsl"\n', encoding="utf-8")
        self.env = dict(os.environ, CODE_INDEX_HOME=str(self.home), HOME=str(self.home))
        self.env.pop("CODE_INDEX_DATA_DIR", None)
        self.daemon = subprocess.Popen([str(program), "daemon", "run"], env=self.env, stdout=subprocess.DEVNULL,
                                       stderr=subprocess.DEVNULL)
        for _ in range(1200):
            out = subprocess.run([str(program), "daemon", "status", "--json"], env=self.env, capture_output=True,
                                 text=True).stdout
            try:
                if [p.get("status") for p in json.loads(out).get("paths", [])] == ["ready"]:
                    break
            except json.JSONDecodeError:
                pass
            time.sleep(0.1)
        else:
            raise SystemExit(f"{who}: индекс {ws} не готов")
        self.client = Client(program, self.config, self.env)
        for _ in range(1200):                     # слой 1С досчитывается после основного индекса
            reply = self.client.call("search_terms", {"query": "Полив"})
            if "indexing" not in reply.text[:300]:
                break
            time.sleep(0.1)

    def close(self):
        self.client.close()
        self.daemon.terminate()
        self.daemon.wait(30)


def questions(name):
    out = []
    for q in json.loads((EXAMPLE / name).read_text(encoding="utf-8")):
        if q.get("vars", {}).get("part") == "ext" and "origin" not in q["vars"]:
            q["vars"]["origin"] = "ext"            # так делает probe.py
        out.append(q)
    return out


def ask_all(stand, qs, base, vars_of=lambda v: v):
    rows = {}
    for q in qs:
        if q["op"] not in ADAPTERS:
            rows[(q["id"], -1)] = {"verdict": "нет адаптера", "canon": None}
            continue
        for number, variant in enumerate(ADAPTERS[q["op"]]):
            if variant.get("needs") and variant["needs"] not in base:
                continue
            row = P.ask(stand.client, "regsorm", {**q, "vars": vars_of(q["vars"])}, variant, dict(base))
            rows[(q["id"], number)] = {"verdict": row["verdict"], "canon": row["canon"], "mode": variant["mode"],
                                       "error": row.get("error"), "tool": row["tool"]}
    return rows


def main_part(who, program):
    ws = WORK / who / "main"
    shutil.copytree(EXAMPLE / "dump" / "base", ws / "base")
    shutil.copytree(EXAMPLE / "dump" / "ext", ws / "extensions" / EXT_NAME)
    stand = Stand(who, program, ws)
    try:
        return ask_all(stand, questions("questions.json"), {"server": "regsorm", "ws": str(ws), "ext_name": EXT_NAME})
    finally:
        stand.close()


def external_part(who, program, names):
    ws = WORK / who / "external"
    shutil.copytree(EXAMPLE / "dump" / "base", ws / X.MAIN_DIR["regsorm"])
    for name, kind in names.items():
        to = ws / X.PLACE["regsorm"][kind].format(name=name)
        to.mkdir(parents=True, exist_ok=True)
        shutil.copy2(EXAMPLE / "external" / f"{name}.xml", to)
        shutil.copytree(EXAMPLE / "external" / name, to / name)
    stand = Stand(who, program, ws)
    try:
        qs = [q for q in questions("external-questions.json") if not X.no_way("regsorm", q)]
        return ask_all(stand, qs, {"server": "regsorm", "ws": str(ws)}, lambda v: X.ask_vars("regsorm", v, names))
    finally:
        stand.close()


def report(title, original, port):
    print(f"\n{title}")
    differ = []
    for key in sorted(original, key=str):
        o, p = original[key], port.get(key, {})
        mark = "" if o.get("canon") == p.get("canon") and o["verdict"] == p.get("verdict") else "  <- разные ответы"
        if mark:
            differ.append(key)
        print(f"  {key[0]:24} {o.get('mode', '-')}/{key[1]:<2} {o.get('tool', '')[:40]:40} оригинал {o['verdict']:10} "
              f"порт {p.get('verdict', '-'):10}{mark}")
        if mark:
            print(f"      оригинал: {str(o.get('canon'))[:300]}\n      порт:     {str(p.get('canon'))[:300]}")
            if p.get("error"):
                print(f"      ошибка порта: {p['error'][:300]}")
    worse = [k for k in original if original[k]["verdict"] == "ok" and port.get(k, {}).get("verdict") != "ok"]
    print(f"  вариантов {len(original)}, ответы разные у {len(differ)}, у оригинала верно, у порта нет: {len(worse)}")
    return differ


def main():
    results = {}
    for who, program in (("original", ORIGINAL), ("port", PORT)):
        results[(who, "main")] = main_part(who, program)
    X.use_layout("inside")
    names = X.external_names(EXAMPLE / "external")
    X.install("regsorm", names)
    for who, program in (("original", ORIGINAL), ("port", PORT)):
        results[(who, "external")] = external_part(who, program, names)
    differ = report("Конфигурация и расширение (questions.json)", results[("original", "main")], results[("port", "main")])
    differ += report("Внешняя обработка (external-questions.json)", results[("original", "external")],
                     results[("port", "external")])
    print("\nИТОГ: порт ответил как оригинал" if not differ else f"\nИТОГ: разных ответов {len(differ)}")
    shutil.rmtree(WORK, ignore_errors=True)
    sys.exit(1 if differ else 0)


if __name__ == "__main__":
    main()
