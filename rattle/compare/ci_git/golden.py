"""Снимает эталон для tests/original.rs: репозитории и ответы живого оригинала.

    python3 golden.py bsl-indexer ПАПКА_ДЛЯ_РАБОТЫ

Пишет crates/ci_git/tests/fixtures/{repos.tar,answers.jsonl}. Папку для работы программа
создаёт сама, существующую не трогает. Вызовы, ответ на которые зависит от пояса машины,
в эталон не попадают.
"""
import io
import json
import os
import random
import re
import subprocess
import sys
import tarfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import cases
from mcp import Server

OUT = Path(__file__).resolve().parents[2] / "crates/ci_git/tests/fixtures"
NOW = re.compile(r'("resolved_at":")\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d([-+][\d:]+")')
MASKED = r"\1…\2"


class Maker:
    def __init__(self, folder):
        self.folder, self.time, self.zone = folder, 1577862000, "+0300"

    def git(self, *args, stdin=None):
        stamp = f"{self.time} {self.zone}"
        env = dict(cases.ENV, GIT_AUTHOR_DATE=stamp, GIT_COMMITTER_DATE=stamp, GIT_AUTHOR_NAME="Автор Первый",
                   GIT_AUTHOR_EMAIL="a@example.com", GIT_COMMITTER_NAME="Комитер", GIT_COMMITTER_EMAIL="c@example.com")
        out = subprocess.run(["git", "-c", "protocol.file.allow=always", "-C", self.folder, *args], env=env, input=stdin, capture_output=True)
        if out.returncode:
            sys.exit(f"git {args}: {out.stderr.decode()}")
        return out.stdout.decode("utf-8", "replace").strip()

    def write(self, path, data):
        full = Path(self.folder, path)
        full.parent.mkdir(parents=True, exist_ok=True)
        full.write_bytes(data if isinstance(data, bytes) else data.encode())

    def drop(self, path):
        Path(self.folder, path).unlink()

    def commit(self, message, zone="+0300", step=90000):
        self.time += step
        self.zone = zone
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-F", "-", stdin=message if isinstance(message, bytes) else message.encode())


def procedures(*names, body="\tА = 1;"):
    return "".join(f"Процедура {n}() Экспорт\n{body}\nКонецПроцедуры\n\n" for n in names)


def rust(count, mark=""):
    return "".join(f"fn step_{n}(x: i32) -> i32 {{\n    let y = x + {n};{mark if n % 7 == 3 else ''}\n    y\n}}\n\n" for n in range(count))


def form_bin(module, layout="{27,{18}}"):
    """Обычная форма 1С: контейнер с документами `form` и `module`."""
    none = 0x7FFFFFFF
    block = lambda size, data, space: f"\r\n{size:08x} {space:08x} {none:08x} \r\n".encode() + data.ljust(space, b"\0")
    out, contents = b"\xff\xff\xff\x7f" + (512).to_bytes(4, "little") + bytes(8), b""
    base = len(out) + 31 + 512
    body = b""
    for name, text in (("form", layout), ("module", module)):
        head = bytes(20) + name.encode("utf-16-le") + bytes(4)
        data = text.encode()
        contents += (base + len(body)).to_bytes(4, "little")
        body += block(len(head), head, len(head))
        contents += (base + len(body)).to_bytes(4, "little") + none.to_bytes(4, "little")
        body += block(len(data), data, max(len(data), 8))
    return out + block(len(contents), contents, 512) + body


def history(m):
    """Основной репозиторий: слияние, переименования, CRLF, кириллица, двоичные файлы."""
    m.git("init", "-q", "-b", "main")
    m.write(".gitattributes", "*.py diff=python\n*.lock -diff\ndocs/*.txt text\n")
    m.write("base/Documents/Заказ/Ext/ObjectModule.bsl", "\ufeff" + procedures("ПередЗаписью", "ПриЗаписи").replace("\n", "\r\n"))
    m.write("base/CommonModules/Общий/Ext/Module.bsl", procedures("Рассчитать", "Проверить", "Заполнить"))
    m.write("src/lib.rs", rust(40))
    m.write("src/старый файл.rs", rust(12, " // старое"))
    m.write("tool.py", "class A:\n    def one(self):\n        return 1\n\n    def two(self):\n        return 2\n\n\ndef three():\n    return 3\n")
    m.write("data.bin", bytes(range(256)) * 4)
    m.write("Cargo.lock", "a\nb\n")
    m.write("docs/чтение.txt", "первая\nвторая\nтретья")
    m.write("win.txt", "строка в другой кодировке\n".encode("cp1251"))
    m.commit("первый\n\nс подробностями")
    m.write("src/lib.rs", rust(40, " // правка"))
    m.commit("правка в rust", "-0530")
    m.git("tag", "v1")
    m.git("mv", "src/старый файл.rs", "src/новый.rs")
    m.write("src/новый.rs", rust(12, " // старое") + rust(1))
    m.commit("переименование")
    m.git("checkout", "-q", "-b", "ветка/правки")
    m.write("base/CommonModules/Общий/Ext/Module.bsl", procedures("Рассчитать", "Проверить", "Новая", "Заполнить"))
    form = "base/Catalogs/Товары/Forms/Обычная/Ext/Form.bin"
    m.write(form, form_bin("\ufeff" + procedures("ПриОткрытии", "ПослеОткрытия", "Закрыть").replace("\n", "\r\n")))
    m.commit("новая процедура", step=3600)
    m.write("base/Catalogs/Товары/Forms/Форма/Ext/Form/Module.bsl", procedures("ПриОткрытии"))
    m.write("External/Обработка/ExternalDataProcessor.obj.bsl", procedures("Выполнить"))
    m.write(form, form_bin(procedures("ПриОткрытии", "Новая", "ПослеОткрытия") + procedures("Закрыть", body="\tБ = 3;"), "{27,{19}}"))
    m.commit("форма и обработка", "+0545")
    m.git("checkout", "-q", "main")
    m.write("base/Documents/Заказ/Ext/ObjectModule.bsl", ("\ufeff" + procedures("ПередЗаписью", "ПриПроведении", body="\tА = 2;")).replace("\n", "\r\n"))
    m.write("data.bin", bytes(range(256)) * 3 + b"end")
    m.write("docs/чтение.txt", "первая\nвторая изменённая\nтретья\n")
    m.commit("правка в основной ветке")
    m.time += 100
    m.git("merge", "-q", "--no-ff", "-m", "слияние ветки", "ветка/правки")
    m.git("tag", "-a", "v2", "-m", "выпуск")
    m.git("gc", "-q", "--aggressive", "--prune=now")
    m.write("tool.py", "class A:\n    def one(self):\n        return 10\n\n    def two(self):\n        return 2\n\n\ndef three():\n    return 30\n\n\ndef four():\n    pass\n")
    m.commit("python; " + "длинная тема " * 8, step=-200000)
    m.drop("win.txt")
    m.write("Cargo.lock", "a\nc\n")
    m.write("extensions/Расширение1/CommonModules/О/Ext/Module.bsl", procedures("Ход"))
    m.write("base/Неведомое/Х/a.xml", "<a/>\n")
    os.symlink("src/lib.rs", Path(m.folder, "ссылка"))
    m.git("mv", form, "base/Catalogs/Товары/Forms/Обычная/Ext/Form.bin.old")
    m.write("base/CommonForms/Общая/Ext/Form.bin", form_bin(procedures("ПриОткрытии", "Новая", "ПослеОткрытия"), "{27,{19}}"))
    m.write("base/CommonForms/Закрытая/Ext/Form.bin", b"\xff\xff\xff\x7f" + bytes(64))
    m.commit("удаление и ссылка", step=400000)
    m.write("base/Неведомое/Х/a.xml", "<b/>\n")
    m.write("base/Documents/Заказ/Ext/ObjectModule.bsl", procedures("ПередЗаписью", "ПриПроведении", body="\tА = 2;"))
    os.chmod(Path(m.folder, "tool.py"), 0o755)
    m.git("update-index", "--add", "--cacheinfo", "160000," + "1" * 40 + ",вложенный")
    m.commit("режимы и подмодуль")
    m.git("-c", "i18n.commitEncoding=windows-1251", "commit", "-q", "--allow-empty", "-F", "-", stdin="тема в cp1251".encode("cp1251"))
    m.git("replace", m.git("rev-parse", "HEAD:tool.py"), m.git("hash-object", "-w", "--stdin", stdin=b"def replaced():\n    pass\n"))
    m.git("update-ref", "refs/remotes/origin/main", "main~2")
    m.git("symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")
    m.git("config", "remote.origin.url", "x")
    m.git("config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*")
    m.git("config", "branch.main.remote", "origin")
    m.git("config", "branch.main.merge", "refs/heads/main")


def build(work):
    repos = work / "repos"
    repos.mkdir(parents=True)
    main = Maker(str(repos / "main"))
    Path(main.folder).mkdir()
    history(main)
    outer = Maker(str(repos))
    outer.git("clone", "-q", "--bare", "--shared", "main", "bare.git")
    outer.git("clone", "-q", "--depth", "2", f"file://{repos}/main", "shallow")
    main.git("worktree", "add", "-q", "../tree", "ветка/правки")
    # Пути внутри выгрузки — относительные: её распаковывают где угодно.
    (repos / "tree/.git").write_text("gitdir: ../main/.git/worktrees/tree\n")
    (repos / "main/.git/worktrees/tree/gitdir").write_text("../../../../tree/.git\n")
    (repos / "bare.git/objects/info/alternates").write_text("../../main/.git/objects\n")
    outer.git("init", "-q", "-b", "main", "empty")
    (repos / "broken").mkdir()
    (repos / "broken/.git").write_text("gitdir: missing-git-directory\n")
    (repos / "broken/a.rs").write_text("fn a() {}\n")
    for place in ("config", "logs/HEAD", "logs/refs/heads/main", "logs/refs/remotes/origin/HEAD"):
        file = repos / "shallow/.git" / place
        file.write_text(file.read_text().replace(f"file://{repos}", "file://"))
    for hooks in repos.glob("**/hooks"):
        for sample in hooks.iterdir():
            sample.unlink()
    aliases = [["main", "main", None], ["base", "main/base", None], ["tree", "tree", None], ["bare", "broken", "bare.git"],
               ["shallow", "shallow", None], ["empty", "empty", None], ["broken", "broken", None]]
    return repos, aliases


def pack(repos):
    names = [p for p in repos.rglob("*") if not p.is_dir() or not any(p.iterdir())]
    keep = lambda p: ".git/" in str(p.relative_to(repos)) + "/" or p.name == "a.rs" or p.parent == repos
    # Индекс нужен одному репозиторию: рабочих файлов нет, и атрибуты берутся из него.
    spare = lambda p: p.name in ("ORIG_HEAD", "description", "COMMIT_EDITMSG", "gc.log", "commit-graph") or p.name == "index" and p.parent != repos / "main/.git"
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        for path in sorted(names):
            if not keep(path) or path.is_symlink() or spare(path):
                continue
            entry = tarfile.TarInfo(str(path.relative_to(repos)) + ("/" if path.is_dir() else ""))
            entry.type = tarfile.DIRTYPE if path.is_dir() else tarfile.REGTYPE
            body = b"" if path.is_dir() else path.read_bytes()
            entry.size = len(body)
            entry.mode = 0o755 if path.is_dir() else 0o644
            tar.addfile(entry, io.BytesIO(body))
    return data.getvalue()


def answers(server, calls, root):
    out = []
    for tool, args in calls:
        reply = server.call(tool, args)
        if "error" in reply:
            out.append(None)
            continue
        text = reply["result"]["content"][0]["text"]
        out.append((NOW.sub(MASKED, text).replace(root, "{ROOT}"), bool(reply["result"].get("isError"))))
    return out


def main():
    original, work = str(Path(sys.argv[1]).resolve()), Path(sys.argv[2]).resolve()
    work.mkdir()
    repos, aliases = build(work)
    data = pack(repos)
    # Эталон снимается с того же, что попало в выгрузку, а не с исходных папок.
    root = work / "unpacked"
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        tar.extractall(root, filter="data")
    home = work / "home"
    home.mkdir()
    config = ""
    for alias, folder, path in aliases:
        config += f'[[paths]]\npath = "{root / folder}"\nalias = "{alias}"\ngit = true\n' + (f'git_path = "{root / path}"\n' if path else "") + "\n"
        (root / folder).mkdir(parents=True, exist_ok=True)
    (home / "daemon.toml").write_text(config)
    for folder in dict.fromkeys(a[1] for a in aliases):
        subprocess.run([original, "index", str(root / folder), "--force"], env=dict(cases.ENV, CODE_INDEX_HOME=str(home)), capture_output=True, check=True)
    facts = [cases.Facts(a, str(root / f), str(root / p) if p else None) for a, f, p in aliases]
    weights = {"main": 5, "base": 2, "tree": 2, "bare": 2}
    maker = cases.Cases([f for f in facts for _ in range(weights.get(f.alias, 1))], random.Random(5))
    calls, seen = [], set()
    for n in range(1300):
        tool = cases.TOOLS[n % len(cases.TOOLS)]
        args = maker.make(tool)
        key = tool + json.dumps(args, sort_keys=True, ensure_ascii=False)
        if key not in seen and args.get("repo") in [f.alias for f in facts]:
            seen.add(key)
            calls.append((tool, args))
    # Оригинал на каждый вызов запускает git по нескольку раз, поэтому серверов много.
    parts = 4

    def run(job):
        zone, part = job
        server = Server([original, "serve", "--config", str(home / "daemon.toml")], str(home), {"TZ": zone})
        out = answers(server, calls[part::parts], str(root))
        server.close()
        return out

    zones = ("UTC", "Asia/Tokyo")
    with ThreadPoolExecutor(parts * len(zones)) as pool:
        done = list(pool.map(run, [(zone, part) for zone in zones for part in range(parts)]))
    both = []
    for at in range(len(zones)):
        merged = [None] * len(calls)
        for part in range(parts):
            merged[part::parts] = done[at * parts + part]
        both.append(merged)
    lines, counts, failed = [], {}, {}
    for (tool, args), first, second in zip(calls, *both):
        if first is None or first != second:
            continue
        # Эти отказы даёт сервер до инструмента: у порта ими занят `ci_mcp`.
        if first[0].startswith(('{"error":"path_glob: невалидный glob', '{"error":"параметр \'')):
            continue
        # Одинаковых отказов хватает по нескольку на инструмент.
        if first[1] or first[0].startswith('{"error"') or '"error":' in first[0][:60]:
            kind = tool + re.sub(r'[0-9a-f]{7,40}|"input":"[^"]*"|«[^»]*»', "", first[0])
            failed[kind] = failed.get(kind, 0) + 1
            if failed[kind] > 2:
                continue
        if len(first[0]) > 6000 and counts.get(tool, 0) % 3:
            counts[tool] += 1
            continue
        counts[tool] = counts.get(tool, 0) + 1
        case = {"tool": tool, "args": args, "text": first[0]}
        if first[1]:
            case["is_error"] = True
        lines.append(json.dumps(case, ensure_ascii=False))
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "repos.tar").write_bytes(data)
    (OUT / "answers.jsonl").write_text("\n".join(lines) + "\n")
    print("вызовов", len(calls), "в эталоне", len(lines), "байт", len(data), sum(len(x.encode()) for x in lines))


main()
