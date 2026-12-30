"""Постраничная выдача: по готовым вызовам `page.next_call` до конца, как это делает модель.

Свой стенд с большими ответами. Что в нём лежит, известно заранее, поэтому видно и пропуск, и повтор, и страницу,
за которой нет продолжения, хотя данные остались. Каждый обход проверяет сразу `offset` и параметр, который листает.
"""

from __future__ import annotations

import ast
import re
import subprocess
from pathlib import Path
from typing import Any, Callable, NamedTuple

from . import fixtures as f
from .effects import dig
from .lab import Answer, Lab
from .server import McpClient, Stand
from .stands import settle

MODULES, OWNERS, FIELDS, WIDE, COMMITS, CHANGED, STEPS = 70, 520, 400, 900, 12, 330, 150
DOC, REPORT, REGISTER = "БольшойДокумент", "БольшойОтчёт", "AccumulationRegister.ТоварыНаСкладах"
BODY = "\n".join(f"    step_{i} = 'строка тела номер {i}, она нужна для объёма'" for i in range(40))


def code_files() -> dict[str, str]:
    files = {f"src/m{i:02}.py": f"import json\n\n\ndef same(arg_{i}):\n{BODY}\n    return hot({i})\n\n\nclass Same:\n    \"\"\"Класс {i}.\"\"\"\n    mark = {i}\n{BODY.replace('step_', 'field_')}\n\n\ndef only_{i:02}():\n    return NEEDLE\n\n\ndef dual():\n    pass\n\n\ndual = {i}\n"
             for i in range(MODULES)}
    files |= {f"docs/t{i:02}.md": f"# Глава {i}\n\nслово маячок и ещё текст {i}\n" for i in range(MODULES)}
    files["wide.py"] = "".join(f"def wide_{i:03}(first_argument, second_argument):\n    return {i}\n\n\n" for i in range(WIDE))
    files["root.py"] = "def fan_out():\n" + "".join(f"    leaf_{i:03}()\n" for i in range(300)) + "".join(f"\n\ndef leaf_{i:03}():\n    pass\n" for i in range(300))
    return files


def _object(tag: str, name: str, props: str = "", kids: str = "") -> str:
    return (f'<?xml version="1.0" encoding="UTF-8"?>\n<MetaDataObject {f.NS_CFG}>\n<{tag} uuid="{f._uuid(tag + name)}"><Properties><Name>{name}</Name>{f._cfg_syn(name)}{props}</Properties>'
            f"<ChildObjects>{kids}</ChildObjects></{tag}>\n</MetaDataObject>\n")


def cf_files() -> dict[str, str]:
    files, names = f.bsl_cfg_files(), []
    records = f'<Posting>Allow</Posting><RegisterRecords><xr:Item xsi:type="xr:MDObjectRef">{REGISTER}</xr:Item></RegisterRecords>'
    for i in range(OWNERS):
        files[f"Documents/Д{i:03}.xml"] = _object("Document", f"Д{i:03}", records)
        names.append(f"<Document>Д{i:03}</Document>")
    attrs = "".join(f._cfg_field("Attribute", f"Реквизит{i:03}", "CatalogRef.Контрагенты", DOC) for i in range(FIELDS))
    files[f"Documents/{DOC}.xml"] = _object("Document", DOC, records, attrs + "<Form>Форма</Form>")
    base = f"Documents/{DOC}/Forms/Форма"
    files[base + ".xml"] = _object("Form", "Форма", "<FormType>Managed</FormType>")
    files[base + "/Ext/Form.xml"] = ('<?xml version="1.0" encoding="UTF-8"?>\n<Form xmlns="http://v8.1c.ru/8.3/xcf/logform">\n<ChildItems>' + "".join(
        f'<InputField name="Поле{i:03}" id="{i + 1}"><Events><Event name="OnChange">Поле{i:03}ПриИзменении</Event></Events></InputField>' for i in range(FIELDS)) + "</ChildItems>\n</Form>\n")
    files[base + "/Ext/Form/Module.bsl"] = "".join(f"&НаКлиенте\nПроцедура Поле{i:03}ПриИзменении(Элемент)\nКонецПроцедуры\n\n" for i in range(FIELDS))
    files[f"Documents/{DOC}/Ext/ObjectModule.bsl"] = ("Процедура ОбработкаПроведения(Отказ, РежимПроведения)\n" + "".join(f"    Шаг{i:03}();\n" for i in range(STEPS)) + "КонецПроцедуры\n"
                                                         + "".join(f"\nПроцедура Шаг{i:03}()\n    Движения.ТоварыНаСкладах.Добавить();\nКонецПроцедуры\n" for i in range(STEPS)))
    fields = "".join(f'    <field xsi:type="DataSetFieldField"><dataPath>Поле{i:03}</dataPath><field>Поле{i:03}</field></field>\n' for i in range(FIELDS))
    head, tail = f.DCS.split("<field ", 1)[0], f.DCS[f.DCS.rindex("</field>\n") + 9:]
    files[f"Reports/{REPORT}.xml"] = _object("Report", REPORT, f"<MainDataCompositionSchema>Report.{REPORT}.Template.Схема</MainDataCompositionSchema>", "<Template>Схема</Template>")
    files[f"Reports/{REPORT}/Templates/Схема.xml"] = _object("Template", "Схема", "<TemplateType>DataCompositionSchema</TemplateType>")
    files[f"Reports/{REPORT}/Templates/Схема/Ext/Template.xml"] = head + fields.lstrip() + tail
    names += [f"<Document>{DOC}</Document>", f"<Report>{REPORT}</Report>"]
    for i in range(MODULES):
        files[f"CommonModules/М{i:02}.xml"] = _object("CommonModule", f"М{i:02}", "<Global>false</Global><Server>true</Server>")
        files[f"CommonModules/М{i:02}/Ext/Module.bsl"] = f"Процедура Своя{i:02}() Экспорт\n    ОбщегоНазначения.СообщитьПользователю({i});\n    РаботаСЗаказами.ОбработатьЗаказ({i});\nКонецПроцедуры\n"
        names.append(f"<CommonModule>М{i:02}</CommonModule>")
    files["CommonModules/М00/Ext/Module.bsl"] += "\nПроцедура Блоки()\n" + "    Для Каждого Строка Из Таблица Цикл\n    КонецЦикла;\n" * 40 + "КонецПроцедуры\n"
    files["Configuration.xml"] = files["Configuration.xml"].replace("</ChildObjects>", "".join(names) + "</ChildObjects>")
    return files


def history(root: Path) -> None:
    root.mkdir(parents=True)

    def git(*args: str, day: int = 1) -> None:
        when = f"2024-01-{day:02}T12:00:00+00:00"
        subprocess.run(["git", "-C", str(root), *args], env={**f.git_env(), "GIT_AUTHOR_DATE": when, "GIT_COMMITTER_DATE": when}, check=True, capture_output=True)
    git("init", "-q", "-b", "main")
    for name, value in f.GIT_SETTINGS:
        git("config", name, value)
    for n in range(COMMITS):
        if n == 0:
            f.write_all(root, {f"pkg/c{i:03}.py": f"def changed_{i:03}():\n    return 0\n" for i in range(CHANGED)})
        if n == COMMITS - 1:  # последний коммит меняет больше 300 файлов: столько инструмент берёт за один вызов
            f.write_all(root, {f"pkg/c{i:03}.py": f"def changed_{i:03}():\n    return 1\n" for i in range(CHANGED)})
        f.write(root / "log.txt", "".join(f"строка {n} номер {i}\n" for i in range(200)))
        git("add", "-A", day=n + 1)
        git("commit", "-q", "-m", f"коммит {n:02}", day=n + 1)


class Walk(NamedTuple):
    tool: str
    param: str
    args: dict[str, Any]
    rows: Callable[[Any], Any]  # записи страницы: список или текст
    want: Any  # сколько записей всего или имена, каждое из которых обязано встретиться ровно один раз
    name: Callable[[Any], str] = str
    limit: int = 400  # больше страниц не бывает


def _files(b: Any) -> list[str]:
    return [f"{p}:{x}" for p, xs in (dig(b, "files") or {}).items() for x in xs]


def _texts(items: Any, pattern: str) -> list[str]:
    """Имена из записей: у каждого инструмента запись своя, а имена в эталоне приметные."""
    return [m for x in items or [] for m in dict.fromkeys(re.findall(pattern, str(x)))]


PAGE, CODE, CF, GIT = {"max_response_bytes": 4000}, {"repo": "code"}, {"repo": "cf"}, {"repo": "hist"}
FULL = f"Document.{DOC}"
result = lambda b: b if isinstance(b, list) else dig(b, "result") or []  # noqa: E731
SAME = [f"src/m{i:02}.py" for i in range(MODULES)]
ATTRS, INPUTS = [f"Реквизит{i:03}" for i in range(FIELDS)], [f"Поле{i:03}" for i in range(FIELDS)]
DOCS = sorted([f"Document.Д{i:03}" for i in range(OWNERS)] + [FULL, "Document.ЗаказКлиента"])
FUNCS = [f"changed_{i:03}" for i in range(CHANGED)]
where = lambda x: x.get("path") or x.get("file_path")  # noqa: E731
WALKS = [
    Walk("get_callers", "offset", {**CODE, "function_name": "hot", "limit": 9}, result, SAME, where),
    Walk("get_callees", "offset", {**CODE, "function_name": "fan_out", "limit": 70}, result, [f"leaf_{i:03}" for i in range(300)], lambda x: x["callee"]),
    Walk("get_imports", "offset", {**CODE, "module": "json", "limit": 13}, result, SAME, where),
    Walk("get_function", "offset", {**CODE, "name": "same"}, result, SAME, where),
    Walk("get_class", "offset", {**CODE, "name": "Same"}, result, SAME, where),
    Walk("find_symbol", "offset", {**CODE, "name": "dual", "limit": 17}, lambda b: [f"{where(x)}|{k}" for k in ("functions", "variables") for x in dig(b, k) or []], [f"{p}|{k}" for p in SAME for k in ("functions", "variables")]),
    Walk("search_function", "offset", {**CODE, "query": "same", "limit": 11}, result, SAME, where),
    Walk("search_class", "offset", {**CODE, "query": "same", "limit": 11}, result, SAME, where),
    Walk("search_text", "offset", {**CODE, "query": "маячок", "limit": 11}, result, [f"docs/t{i:02}.md" for i in range(MODULES)], where),
    Walk("list_files", "offset", {**CODE, "limit": 11}, result, sorted([*SAME, *(f"docs/t{i:02}.md" for i in range(MODULES)), "wide.py", "root.py"]), lambda x: x.split(" | ")[0]),
    Walk("grep_code", "offset", {**CODE, "pattern": "NEEDLE", "limit": 9}, _files, SAME, lambda x: x.split(":")[0]),
    Walk("grep_text", "offset", {**CODE, "pattern": "маячок", "limit": 9}, _files, [f"docs/t{i:02}.md" for i in range(MODULES)], lambda x: x.split(":")[0]),
    Walk("grep_body", "offset", {**CODE, "pattern": "NEEDLE", "limit": 9}, _files, SAME, lambda x: x.split(":")[0]),
    Walk("get_call_tree", "offset", {**CODE, "root": "fan_out", "max_nodes": 40}, lambda b: dig(b, "edges") or [], [f"leaf_{i:03}" for i in range(300)], lambda x: x["callee"]),
    Walk("get_file_summary", "list", {**CODE, "path": "wide.py", "list": True}, lambda b: _texts(dig(b, "items"), r"wide_\d+"), [f"wide_{i:03}" for i in range(WIDE)]),
    Walk("get_file_summary", "offset", {**CODE, "path": "wide.py"}, lambda b: _texts(dig(b, "items"), r"wide_\d+"), [f"wide_{i:03}" for i in range(WIDE)]),
    Walk("bsl_sql", "offset", {**CF, "sql": "SELECT full_name FROM metadata_objects WHERE full_name LIKE 'Document.Д%' ORDER BY 1", "limit": 60}, lambda b: dig(b, "rows") or [], [f"Document.Д{i:03}" for i in range(OWNERS)], lambda x: x[0]),
    Walk("query_call_sites", "files_offset", {**CF, "callee": "РаботаСЗаказами.ОбработатьЗаказ"}, lambda b: dig(b, "calls") or [], sorted([f"Своя{i:02}" for i in range(MODULES)] + ["ОбработкаПроведения"]), lambda x: x["caller"]),
    Walk("query_call_sites", "offset", {**CF, "path": f"Documents/{DOC}/Ext/ObjectModule.bsl", "limit": 40}, lambda b: [x for x in dig(b, "calls") or [] if x["callee"].startswith("Шаг")], [f"Шаг{i:03}" for i in range(STEPS)], lambda x: x["callee"]),
    Walk("get_node_structure", "offset", {**CF, "name": "Блоки", "limit": 6}, lambda b: dig(b, "blocks") or [], 40, lambda x: str(x["line_start"])),
    Walk("search_terms", "offset", {**CF, "query": "своя", "limit": 9}, lambda b: dig(b, "results") or [], [f"Своя{i:02}" for i in range(MODULES)], lambda x: x["proc_key"].split("::")[-1]),
    Walk("get_register_writers", "offset", {**CF, "object": REGISTER}, lambda b: dig(b, "writers") or [], DOCS, lambda x: x if isinstance(x, str) else x.get("document") or x.get("object") or str(x)),
    Walk("get_object_profile", "list", {**CF, "full_name": FULL, "list": True, **PAGE}, lambda b: _texts(dig(b, "items"), r"Реквизит\d+"), ATTRS),
    Walk("get_object_profile", "offset", {**CF, "full_name": FULL, "list": True, "max_response_bytes": 9000}, lambda b: _texts(dig(b, "items"), r"Реквизит\d+"), ATTRS),
    Walk("get_form_handlers", "list", {**CF, "owner_full_name": FULL, "list": True, **PAGE}, lambda b: _texts(dig(b, "items"), r"Поле\d+(?!\d*При)"), INPUTS),
    Walk("get_form_handlers", "offset", {**CF, "owner_full_name": FULL, **PAGE}, lambda b: _texts(dig(b, "items"), r"Поле\d+(?!\d*При)"), INPUTS),
    Walk("get_dcs_schema", "list", {**CF, "full_name": f"Report.{REPORT}", "list": True, **PAGE}, lambda b: _texts(dig(b, "items"), r"Поле\d+"), INPUTS),
    Walk("get_dcs_schema", "offset", {**CF, "full_name": f"Report.{REPORT}", **PAGE}, lambda b: _texts(dig(b, "items"), r"Поле\d+"), INPUTS),
    Walk("posting_map", "list", {**CF, "object": FULL, "list": True, **PAGE}, lambda b: [x["procedure"] for x in dig(b, "items") or [] if x.get("section") == "writes"], [f"Шаг{i:03}" for i in range(STEPS)]),
    Walk("posting_map", "offset", {**CF, "object": FULL, "offset": 1, **PAGE}, lambda b: [x["procedure"] for x in dig(b, "items") or [] if x.get("section") == "writes"], [f"Шаг{i:03}" for i in range(STEPS)]),
    Walk("find_references", "offset", {**CF, "object": "Catalog.Контрагенты", "section": "data_refs", **PAGE}, lambda b: _texts(dig(b, "items"), r"Реквизит\d+"), ATTRS),
    Walk("get_data_links", "offset", {**CF, "object": FULL, "direction": "out", "limit": 30}, lambda b: _texts(dig(b, "out"), r"Реквизит\d+"), ATTRS),
    Walk("git_log", "offset", {**GIT, "limit": 5}, lambda b: dig(b, "commits") or [], [f"коммит {i:02}" for i in range(COMMITS)], lambda x: x["subject"]),
    Walk("git_changed_files", "offset", {**GIT, "from": "HEAD~1", "limit": 40}, lambda b: dig(b, "files") or [], sorted([f"pkg/c{i:03}.py" for i in range(CHANGED)] + ["log.txt"]), where),
    Walk("git_changed_functions", "files_offset", {**GIT, "from": "HEAD~1", "limit": 500}, lambda b: _texts([dig(b, "functions") or b], r"changed_\d{3}"), FUNCS),
    Walk("git_changed_functions", "offset", {**GIT, "from": "HEAD~1", "path_glob": "pkg/c1*.py", "limit": 45}, lambda b: _texts([dig(b, "functions") or b], r"changed_\d{3}"), FUNCS[100:200]),
    Walk("git_changes_by_object", "offset", {**GIT, "from": "HEAD~1", "limit": 1}, lambda b: dig(b, "objects") or [], None),
    Walk("git_diff", "offset", {**GIT, "from": "HEAD~1", "path": "log.txt", "max_chars": 1000}, lambda b: dig(b, "patch"), [f"{s}строка {n} номер {i}" for s, n in (("-", COMMITS - 2), ("+", COMMITS - 1)) for i in range(200)]),
    Walk("git_show_file", "offset", {**GIT, "path": "log.txt", "max_chars": 700}, lambda b: dig(b, "content"), [f"строка {COMMITS - 1} номер {i}" for i in range(200)]),
]


def parsed(call: str) -> tuple[str, dict[str, Any]]:
    """Готовый вызов из ответа: модель повторяет его дословно."""
    text = re.sub(r"\b(true|false|null)\b(?=\s*[,)\]])", lambda m: {"true": "True", "false": "False", "null": "None"}[m.group()], call)
    node = ast.parse(re.sub(r"(?<=[(, ])from=", "from_=", text), mode="eval").body  # from - слово самого Python
    return node.func.id, {(k.arg or "").rstrip("_"): ast.literal_eval(k.value) for k in node.keywords}  # type: ignore[attr-defined]


def pages(client: McpClient, w: Walk) -> tuple[list[Any], int, str, Answer]:
    """Все записи, число страниц, что не так и последний ответ."""
    seen, args, out, count = set(), dict(w.args), [], 0
    while True:
        a = Answer(w.tool, args, client.call(w.tool, args))
        count += 1
        if a.error:
            return out, count, f"страница {count}: {a.error}", a
        rows = w.rows(a.body)
        out.append(rows) if isinstance(rows, str) else out.extend(rows or [])
        page = dig(a.data, "page") or dig(a.body, "page") or {}
        call = page.get("next_call")
        if not call:
            return out, count, "есть продолжение, но нет next_call" if page.get("has_more") else "", a
        if count >= w.limit or call in seen:
            return out, count, f"страницы не кончаются: {count}, {call[:200]}", a
        seen.add(call)
        try:
            tool, args = parsed(call)
        except (SyntaxError, ValueError, AttributeError) as exc:
            return out, count, f"готовый вызов не разбирается: {exc}: {call[:200]}", a
        if tool != w.tool:
            return out, count, f"готовый вызов ведёт в {tool}", a


def judge(w: Walk, got: list[Any]) -> str:
    """Чего не хватает и что повторилось."""
    if got and isinstance(got[0], str) and isinstance(w.want, list) and w.tool in ("git_diff", "git_show_file"):
        have = "".join(got).splitlines()
        lost = [x for x in w.want if have.count(x) != 1]
        return f"строк не ровно по одной: {len(lost)}, например {lost[:3]}" if lost else ""
    if isinstance(w.want, int):
        return "" if len(got) == w.want else f"записей {len(got)}, а должно быть {w.want}"
    names = [w.name(x) for x in got]
    if w.want is None:
        return ""
    lost, twice = [x for x in w.want if x not in names], sorted({x for x in names if names.count(x) > 1})
    alien = [x for x in names if x not in w.want]
    return "; ".join(t for t in (f"пропущено {len(lost)}: {lost[:3]}" if lost else "", f"повторено {len(twice)}: {twice[:3]}" if twice else "", f"лишнее {len(alien)}: {alien[:3]}" if alien else "") if t)


def run(lab: Lab, binary: Path, ws: Path) -> None:
    f.write_all(ws / "code", code_files())
    f.write_all(ws / "cf", cf_files())
    history(ws / "hist")
    st = Stand(binary, ws, [{"alias": "code", "path": ws / "code", "language": "python"}, {"alias": "cf", "path": ws / "cf", "language": "bsl"}, {"alias": "hist", "path": ws / "hist", "language": "python", "git": True}])
    try:
        st.start()
        settle(st, 60)
        client = McpClient(st.client.url)
        client.connect()
        for w in WALKS:
            if w.tool in lab.schema and w.param not in lab.params(w.tool):
                continue
            title = f"Все страницы по next_call дают весь ответ ({w.param})"
            try:
                got, count, wrong, last = pages(client, w)
                wrong = wrong or judge(w, got) or ("" if count > 1 or w.want is None else "ответ уместился в одну страницу: проверять нечего")
            except Exception as exc:  # noqa: BLE001 - ответ не той формы
                got, count, wrong, last = [], 0, f"{type(exc).__name__}: {exc}", None
            lab.add(f"{w.tool}.{w.param}.effect", title, not wrong, tool=w.tool, param=w.param, area="param", sev="major", cause=f"pages-{w.tool}", call=last,
                    expected="каждая запись ровно один раз, последняя страница без продолжения", actual=f"страниц {count}, записей {len(got)}. {wrong}".strip())
            beyond = Answer(w.tool, {**w.args, w.param if "offset" in w.param else "offset": 10**6}, client.call(w.tool, {**w.args, w.param if "offset" in w.param else "offset": 10**6}))
            page = dig(beyond.data, "page") or dig(beyond.body, "page") or {}
            rows = None if beyond.error else w.rows(beyond.body)
            lab.add(f"{w.tool}.{w.param}.beyond", f"За концом набора пусто и продолжения нет ({w.param})", not beyond.error and not rows and not page.get("next_call"), tool=w.tool, param=w.param, area="param", sev="minor",
                    cause=f"pages-{w.tool}", call=beyond, expected="пустая страница без next_call", actual=beyond.short())
    finally:
        st.stop()
