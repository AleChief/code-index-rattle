#!/usr/bin/env python3
"""Скорость и память порта против оригинала: обе программы по очереди на одной машине.

    python3 -I bench.py --original bsl-indexer --port ci_mcp --runs 5 --out bench.json \\
        --stand ssl:bsl:/путь/ssl_3_1/src/cf --stand rust:rust:/путь/orig-rust --stand ts:typescript:/путь/vscode

Каждый повтор: индекс папки строится с нуля демоном (`daemon run`), затем сервер по stdio (`serve --transport stdio`)
отвечает на вызовы инструментов поиска, потом в файл дописывается функция и замеряется, когда её видно. Повторы идут
так: порт, оригинал, порт, оригинал... В таблице - медиана повторов и разброс (наименьшее - наибольшее).

Что меряется:
- полный индекс: от запуска демона до `ready` у всех папок (у 1С ещё и до ответа инструмента 1С без `indexing`);
  время процессора демона за это время, наибольшая память демона;
- размер индекса на диске;
- время до первого ответа: от запуска сервера до ответа на первый `tools/call`;
- каждый инструмент поиска: пять разных запросов за повтор (повторов одного запроса нет, кэш ответов оригинала не
  срабатывает), в повторе берётся медиана пяти;
- видимость правки: от записи файла до ответа `search_function`, в котором новая функция есть;
- память сервера после всех вызовов и демона в покое.

Запросы берутся из самих файлов (имена функций и классов), одни и те же для обеих программ.
"""
import argparse, json, os, random, re, shutil, signal, statistics, subprocess, sys, tempfile, time

NAMES = {
    "bsl": re.compile(r"^\s*(?:Функция|Процедура)\s+([А-Яа-яЁёA-Za-z_][А-Яа-яЁёA-Za-z_0-9]{5,})\s*\(", re.M | re.I),
    "rust": re.compile(r"\bfn\s+([a-z_][a-z0-9_]{5,})\s*[<(]"),
    "typescript": re.compile(r"\bfunction\s+([A-Za-z_][A-Za-z0-9_]{5,})\s*[<(]"),
}
CLASSES = {
    "rust": re.compile(r"\bstruct\s+([A-Z][A-Za-z0-9_]{4,})\b"),
    "typescript": re.compile(r"\bclass\s+([A-Z][A-Za-z0-9_]{4,})\b"),
}
SUFFIX = {"bsl": ".bsl", "rust": ".rs", "typescript": ".ts"}
NEW_FUNCTION = {
    "bsl": "\nПроцедура {name}() Экспорт\nКонецПроцедуры\n",
    "rust": "\npub fn {name}() {{}}\n",
    "typescript": "\nexport function {name}(): void {{}}\n",
}
# Файлы индекса каждой программы в .code-index (блокировки не считаются).
INDEX_FILES = {
    "original": ("index.db", "index.db-wal"),
    "port": ("index.rattle", "index.rattle.files", "index.rattle.changes", "bsl.rattle", "bsl.rattle.changes"),
}


def proc_value(pid, key):
    """Значение из /proc/PID/status в МБ (VmRSS, VmHWM)."""
    try:
        for line in open(f"/proc/{pid}/status"):
            if line.startswith(key + ":"):
                return int(line.split()[1]) / 1024
    except FileNotFoundError:
        pass
    return None


def cpu_seconds(pid):
    """Время процессора процесса и его потоков, с."""
    fields = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def sample_files(root, language):
    """Файлы нужного языка, отсортированные: одинаковые для обеих программ."""
    out = []
    for folder, dirs, files in os.walk(root):
        dirs[:] = sorted(d for d in dirs if not d.startswith(".") and d != "node_modules")
        for name in sorted(files):
            if name.endswith(SUFFIX[language]):
                out.append(os.path.join(folder, name))
    return out


def pick_queries(root, language, count=5, seed=7):
    """Имена функций и классов, которые есть в файлах; для grep - те же имена."""
    rnd = random.Random(seed)
    files = sample_files(root, language)
    functions, classes = [], []
    for path in rnd.sample(files, min(len(files), 400)):
        text = open(path, encoding="utf-8", errors="replace").read()
        functions += NAMES[language].findall(text)
        if language in CLASSES:
            classes += CLASSES[language].findall(text)
    functions = sorted(set(functions))
    classes = sorted(set(classes))
    return {
        "functions": rnd.sample(functions, count),
        "classes": rnd.sample(classes, count) if classes else [],
        "edit_file": files[len(files) // 2],
    }


class Server:
    """`serve --transport stdio`: вызовы MCP построчно."""

    def __init__(self, program, env, config):
        self.started = time.perf_counter()
        self.proc = subprocess.Popen(
            [program, "serve", "--transport", "stdio", "--config", config],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env, text=True)
        self.next = 1
        hello = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "bench", "version": "0"}}
        self.request("initialize", hello)
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message):
        self.proc.stdin.write(json.dumps(message, ensure_ascii=False) + "\n")
        self.proc.stdin.flush()

    def request(self, method, params):
        number = self.next
        self.next += 1
        self.send({"jsonrpc": "2.0", "id": number, "method": method, "params": params})
        while True:
            line = self.proc.stdout.readline()
            if not line:
                raise RuntimeError(f"сервер закрыл вывод на {method}")
            answer = json.loads(line)
            if answer.get("id") == number:
                return answer

    def call(self, tool, **arguments):
        """Текст ответа и время вызова в мс."""
        started = time.perf_counter()
        answer = self.request("tools/call", {"name": tool, "arguments": arguments})
        took = (time.perf_counter() - started) * 1000
        if "error" in answer:
            raise RuntimeError(f"{tool}: {answer['error']}")
        text = "".join(part.get("text", "") for part in answer["result"].get("content", []))
        return text, took

    def close(self):
        self.proc.stdin.close()
        try:
            self.proc.wait(10)
        except subprocess.TimeoutExpired:
            self.proc.kill()


def tool_calls(language, queries, alias):
    """Вызовы инструментов поиска: имя -> список аргументов (пять разных)."""
    names = queries["functions"]
    calls = {
        "search_function": [{"repo": alias, "query": name} for name in names],
        "search_text": [{"repo": alias, "query": name} for name in names],
        "find_symbol": [{"repo": alias, "name": name} for name in names],
        "get_function": [{"repo": alias, "name": name} for name in names],
        "get_callers": [{"repo": alias, "function_name": name} for name in names],
        "get_callees": [{"repo": alias, "function_name": name} for name in names],
        "grep_code": [{"repo": alias, "pattern": name} for name in names],
        "grep_body": [{"repo": alias, "pattern": name} for name in names],
        "grep_text": [{"repo": alias, "pattern": name} for name in names],
        "list_files": [{"repo": alias, "pattern": f"*{name[:4]}*"} for name in names],
        # Маска пути: отбор идёт через GLOB (`ci_proved::glob`, Р82).
        "grep_code+path_glob": [{"repo": alias, "pattern": name, "path_glob": f"*{SUFFIX[language]}"} for name in names],
    }
    if queries["classes"]:
        calls["search_class"] = [{"repo": alias, "query": name} for name in queries["classes"]]
        calls["get_class"] = [{"repo": alias, "name": name} for name in queries["classes"]]
    if language == "bsl":
        calls["search_terms"] = [{"repo": alias, "query": name} for name in names]
    return calls


def daemon_status(program, env):
    out = subprocess.run([program, "daemon", "status", "--json"], env=env, capture_output=True, text=True).stdout
    try:
        return json.loads(out)
    except json.JSONDecodeError:
        return {}


def one_run(who, program, stand, queries, run, work):
    alias, language, root = stand
    home = tempfile.mkdtemp(prefix=f"{who}-", dir=work)
    shutil.rmtree(os.path.join(root, ".code-index"), ignore_errors=True)
    config = os.path.join(home, "daemon.toml")
    with open(config, "w") as f:
        f.write(f'[daemon]\nhttp_port = 0\nlog_level = "warn"\n[[paths]]\npath = "{root}"\nalias = "{alias}"\nlanguage = "{language}"\n')
    env = dict(os.environ, CODE_INDEX_HOME=home, HOME=home)
    env.pop("CODE_INDEX_DATA_DIR", None)
    result = {}

    # Полный индекс.
    started = time.perf_counter()
    daemon = subprocess.Popen([program, "daemon", "run"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    peak = 0.0
    try:
        while True:
            peak = max(peak, proc_value(daemon.pid, "VmHWM") or 0)
            paths = daemon_status(program, env).get("paths", [])
            if paths and all(p.get("status") == "ready" for p in paths):
                break
            if daemon.poll() is not None:
                raise RuntimeError(f"{who}: демон завершился")
            time.sleep(0.05)
        server = Server(program, env, config)
        if language == "bsl":
            # Слой 1С строится после основного индекса: ждём, пока инструмент 1С перестанет отвечать `indexing`.
            while True:
                text, _ = server.call("search_terms", repo=alias, query=queries["functions"][0])
                if '"indexing"' not in text and "indexing" not in text[:200]:
                    break
                time.sleep(0.05)
        result["index_s"] = time.perf_counter() - started
        result["index_cpu_s"] = cpu_seconds(daemon.pid)
        result["index_peak_mb"] = max(peak, proc_value(daemon.pid, "VmHWM") or 0)
        server.close()
        folder = os.path.join(root, ".code-index")
        result["index_mb"] = sum(
            os.path.getsize(os.path.join(folder, name)) for name in INDEX_FILES[who]
            if os.path.exists(os.path.join(folder, name))) / 1e6

        # Время до первого ответа.
        server = Server(program, env, config)
        server.call("search_function", repo=alias, query=queries["functions"][0])
        result["first_answer_ms"] = (time.perf_counter() - server.started) * 1000

        # Инструменты поиска.
        result["tools_ms"] = {}
        result["tools_empty"] = {}
        for tool, variants in tool_calls(language, queries, alias).items():
            times, empty = [], 0
            for arguments in variants:
                text, took = server.call(tool.split("+")[0], **arguments)
                times.append(took)
                empty += '"error"' in text[:300] or "isError" in text[:300]
            result["tools_ms"][tool] = statistics.median(times)
            result["tools_empty"][tool] = empty

        # Видимость правки.
        path = queries["edit_file"]
        name = f"bench_edit_{who}_{run}"
        original_text = open(path, "rb").read()
        try:
            with open(path, "ab") as f:
                f.write(NEW_FUNCTION[language].format(name=name).encode())
            written = time.perf_counter()
            while True:
                text, _ = server.call("search_function", repo=alias, query=name)
                if name in text:
                    break
                if time.perf_counter() - written > 120:
                    raise RuntimeError(f"{who}: правка не видна за 120 с")
                time.sleep(0.01)
            result["edit_visible_ms"] = (time.perf_counter() - written) * 1000
        finally:
            with open(path, "wb") as f:
                f.write(original_text)
        time.sleep(1)
        result["serve_mb"] = proc_value(server.proc.pid, "VmHWM")
        result["daemon_mb"] = proc_value(daemon.pid, "VmRSS")
        server.close()
    finally:
        daemon.send_signal(signal.SIGTERM)
        try:
            daemon.wait(30)
        except subprocess.TimeoutExpired:
            daemon.kill()
        shutil.rmtree(os.path.join(root, ".code-index"), ignore_errors=True)
        shutil.rmtree(home, ignore_errors=True)
    return result


def spread(values):
    values = [v for v in values if v is not None]
    if not values:
        return "-"
    def fmt(v):
        return f"{v:.0f}" if v >= 100 else f"{v:.1f}" if v >= 1 else f"{v:.2f}"
    return f"{fmt(statistics.median(values))} ({fmt(min(values))}–{fmt(max(values))})"


def table(stand, runs):
    lines = [f"### {stand}", "", "| | Оригинал | Порт |", "|---|---|---|"]
    rows = [("полный индекс, с", "index_s"), ("процессор демона за индекс, с", "index_cpu_s"),
            ("память демона при индексе, МБ", "index_peak_mb"), ("индекс на диске, МБ", "index_mb"),
            ("первый ответ после запуска сервера, мс", "first_answer_ms"), ("правка видна через, мс", "edit_visible_ms"),
            ("память сервера, МБ", "serve_mb"), ("память демона в покое, МБ", "daemon_mb")]
    for title, key in rows:
        lines.append(f"| {title} | {spread([r[key] for r in runs['original']])} | {spread([r[key] for r in runs['port']])} |")
    tools = sorted(runs["port"][0]["tools_ms"]) if runs["port"] else []
    for tool in tools:
        lines.append(f"| `{tool}`, мс | {spread([r['tools_ms'].get(tool) for r in runs['original']])} | "
                     f"{spread([r['tools_ms'].get(tool) for r in runs['port']])} |")
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--original", required=True)
    parser.add_argument("--port", required=True)
    parser.add_argument("--stand", action="append", required=True, help="имя:язык:папка")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    programs = {"original": os.path.abspath(args.original), "port": os.path.abspath(args.port)}
    work = tempfile.mkdtemp(prefix="bench")
    report = {"started": time.strftime("%Y-%m-%d %H:%M:%S"), "cpus": os.cpu_count(), "stands": {}}
    for spec in args.stand:
        alias, language, root = spec.split(":", 2)
        root = os.path.abspath(root)
        queries = pick_queries(root, language)
        runs = {"original": [], "port": []}
        report["stands"][alias] = {"language": language, "root": root, "queries": queries, "runs": runs}
        for run in range(args.runs):
            for who in ("port", "original"):
                result = one_run(who, programs[who], (alias, language, root), queries, run, work)
                runs[who].append(result)
                print(f"{alias} {who} {run + 1}: индекс {result['index_s']:.1f} с, правка {result['edit_visible_ms']:.0f} мс",
                      flush=True)
                with open(args.out, "w") as f:
                    json.dump(report, f, ensure_ascii=False, indent=1)
        print(table(alias, runs), flush=True)
    shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
